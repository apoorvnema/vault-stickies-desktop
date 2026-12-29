//! Three-way merge for notes with lists, item by item instead of line by line.
//! Older versions of the apps move ticked items to the end of their list, and
//! rows can be dragged, so two ticks or moves anywhere in a list touch the same
//! lines and a line merge calls that a conflict (or, when one row was dragged on
//! both sides, keeps it twice). Here an item is known by its text, so ticks,
//! moves, additions and deletions of different items combine.
//!
//! It is careful rather than clever: `None` means "can't be sure", and the
//! caller falls back to the line merge (and, failing that, keeps both versions).

use std::collections::{HashMap, HashSet};

use crate::remind::{self, NaiveDateTime};

/// Longer notes go to the line merge.
const MAX_LINES: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    indent: String,
    /// `-`, `*`, `+`, or a number with its `.` or `)`.
    marker: String,
    /// For checklist items: ticked or not.
    pub(crate) checked: Option<bool>,
    remind: Option<NaiveDateTime>,
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    /// What the line is known by: a checklist item's text without its reminder,
    /// or for any other line its text and how many times it occurred before.
    key: String,
    /// The line as written (for items, the text after the marker or box).
    text: String,
    item: Option<Item>,
}

fn parse_item(line: &str) -> Option<(Item, &str)> {
    let rest = line.trim_start_matches([' ', '\t']);
    let indent = line[..line.len() - rest.len()].to_string();
    let len = match rest.trim_start_matches(|c: char| c.is_ascii_digit()) {
        r if r.starts_with(['.', ')']) && (2..=10).contains(&(rest.len() + 1 - r.len())) => rest.len() + 1 - r.len(),
        _ if rest.starts_with(['-', '*', '+']) => 1,
        _ => return None,
    };
    let (marker, text) = rest.split_at(len);
    let text = text.strip_prefix(' ')?;
    let marker = marker.to_string();
    if len == 1 {
        for (mark, ticked) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if let Some(text) = text.strip_prefix(mark) {
                return Some((Item { indent, marker, checked: Some(ticked), remind: remind::of_item(text) }, text));
            }
        }
    }
    Some((Item { indent, marker, checked: None, remind: None }, text))
}

/// A checklist item and its text.
pub(crate) fn parse_task(line: &str) -> Option<(Item, &str)> {
    parse_item(line).filter(|(item, _)| item.checked.is_some())
}

/// What a line says without its indent, list marker and box.
pub(crate) fn text_of(line: &str) -> &str {
    parse_item(line).map_or(line, |(_, text)| text).trim()
}

pub(crate) fn has_tasks(body: &str) -> bool {
    body.lines().any(|l| parse_task(l).is_some())
}

/// The body with every number replaced by `write(number, start of its list)`.
/// Same rules as `listNumbers` in the desktop's `ui/lists.js`.
fn with_numbers(body: &str, write: impl Fn(u64, u64) -> u64) -> String {
    struct List {
        indent: usize,
        delim: char,
        start: u64,
        next: u64,
    }
    let mut open: Vec<List> = Vec::new();
    let mut out = String::with_capacity(body.len());
    for full in body.split_inclusive('\n') {
        let line = full.trim_end_matches(['\r', '\n']);
        let Some((item, text)) = parse_item(line) else {
            open.clear();
            out.push_str(full);
            continue;
        };
        let indent = item.indent.len();
        let number = item.marker[..item.marker.len() - 1].parse::<u64>().ok();
        let delim = if number.is_some() { item.marker.chars().last().unwrap_or('.') } else { ' ' };
        open.retain(|l| l.indent < indent || (l.indent == indent && l.delim == delim));
        let Some(number) = number else {
            out.push_str(full);
            continue;
        };
        if open.last().is_none_or(|l| l.indent != indent) {
            open.push(List { indent, delim, start: number, next: number });
        }
        if let Some(list) = open.last_mut() {
            out.push_str(&format!("{}{}{delim} {text}{}", item.indent, write(list.next, list.start), &full[line.len()..]));
            list.next += 1;
        }
    }
    out
}

/// Numbers every list from its first number.
pub(crate) fn number(body: &str) -> String {
    with_numbers(body, |n, _| n)
}

/// Gives all items of a numbered list the number it starts at, so that adding or
/// moving one doesn't change the others. `None` when `number` wouldn't give the
/// same text back (numbers typed by hand), or there are no numbers.
pub(crate) fn unnumber(body: &str) -> Option<String> {
    let bare = with_numbers(body, |_, start| start);
    (number(body) == body && number(&bare) == body).then_some(bare)
}

impl Line {
    /// Whether `other` is this item with its reminder only stopped or snoozed.
    fn same_but_reminder(&self, other: &Line) -> bool {
        match (&self.item, &other.item) {
            (Some(a), Some(b)) if a.remind.is_some() => Item { remind: b.remind, ..a.clone() } == *b && self.key == other.key,
            _ => false,
        }
    }

    /// Nesting depth: headings are above everything, blank lines have none.
    fn depth(&self) -> Option<i64> {
        match &self.item {
            Some(t) => Some(t.indent.len() as i64),
            None if self.text.trim().is_empty() => None,
            None if self.text.starts_with('#') => Some(-1),
            None => Some((self.text.len() - self.text.trim_start().len()) as i64),
        }
    }

    fn write(&self) -> String {
        match &self.item {
            Some(Item { indent, marker, checked: Some(x), .. }) => format!("{indent}{marker} [{}] {}", if *x { 'x' } else { ' ' }, self.text),
            Some(Item { indent, marker, checked: None, .. }) => format!("{indent}{marker} {}", self.text),
            None => self.text.clone(),
        }
    }
}

/// One version of the note.
struct Version {
    lines: Vec<Line>,
    at: HashMap<String, usize>,
}

impl Version {
    fn parse(body: &str) -> Option<Version> {
        let mut lines = Vec::new();
        let mut at = HashMap::new();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for l in body.lines() {
            let mut nth = |text| {
                let n = seen.entry(text).or_default();
                *n += 1;
                *n
            };
            let (key, text, item) = match parse_item(l) {
                Some((item, text)) if item.checked.is_some() => (format!("item {}", remind::strip(text)), text, Some(item)),
                Some((item, text)) => (format!("bullet {} {text}", nth(text)), text, Some(item)),
                None => (format!("line {} {l}", nth(l)), l, None),
            };
            let line = Line { key, text: text.to_string(), item };
            // Two items with the same text can't be told apart.
            if at.insert(line.key.clone(), lines.len()).is_some() {
                return None;
            }
            lines.push(line);
        }
        (lines.len() <= MAX_LINES).then_some(Version { lines, at })
    }

    fn get(&self, key: &str) -> Option<&Line> {
        self.at.get(key).map(|i| &self.lines[*i])
    }

    /// The line each line is nested under: an item for sub-items, a heading for the rest.
    fn parents(&self) -> HashMap<&str, Option<&str>> {
        let mut open: Vec<(i64, &str)> = Vec::new();
        let mut out = HashMap::new();
        for l in &self.lines {
            let Some(d) = l.depth() else { continue };
            open.retain(|(o, _)| *o < d);
            out.insert(l.key.as_str(), open.last().map(|(_, k)| *k));
            open.push((d, &l.key));
        }
        out
    }

    fn other_lines(&self) -> Vec<&str> {
        self.lines.iter().filter(|l| l.item.is_none()).map(|l| l.text.as_str()).collect()
    }

    /// Lines of `base` that are in another order here: the fewest that explain it.
    fn moved(&self, base: &Version) -> HashSet<&str> {
        let common: Vec<(&str, usize)> =
            self.lines.iter().filter_map(|l| base.at.get(&l.key).map(|i| (l.key.as_str(), *i))).collect();
        // The longest run of lines still in the base's order stayed put.
        let mut tails: Vec<usize> = Vec::new();
        let mut before: Vec<Option<usize>> = Vec::new();
        for (i, (_, pos)) in common.iter().enumerate() {
            let k = tails.partition_point(|t| common[*t].1 < *pos);
            before.push(k.checked_sub(1).map(|p| tails[p]));
            if k == tails.len() {
                tails.push(i);
            } else {
                tails[k] = i;
            }
        }
        let mut moved: HashSet<&str> = common.iter().map(|(k, _)| *k).collect();
        let mut stayed = tails.last().copied();
        while let Some(i) = stayed {
            moved.remove(common[i].0);
            stayed = before[i];
        }
        moved
    }
}

/// The side that changed a value wins; `None` when both changed it differently.
fn pick<T: PartialEq + Clone>(base: Option<&T>, ours: &T, theirs: &T) -> Option<T> {
    if ours == theirs || base == Some(theirs) {
        Some(ours.clone())
    } else if base == Some(ours) {
        Some(theirs.clone())
    } else {
        None
    }
}

fn merge_item(base: Option<&Item>, ours: &Item, theirs: &Item) -> Option<Item> {
    Some(Item {
        indent: pick(base.map(|t| &t.indent), &ours.indent, &theirs.indent)?,
        marker: pick(base.map(|t| &t.marker), &ours.marker, &theirs.marker)?,
        checked: pick(base.map(|t| &t.checked), &ours.checked, &theirs.checked)?,
        remind: remind::merge(base.and_then(|t| t.remind), ours.remind, theirs.remind),
    })
}

/// Merges two edits of a body with lists. `None`: there are none, or it is not
/// certain what the result should be.
pub(crate) fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    // The apps leave an empty line under the frontmatter, Obsidian needn't.
    let lead = |s: &str| s.len() - s.trim_start_matches('\n').len();
    let blank = pick(Some(&lead(base)), &lead(ours), &lead(theirs)).unwrap_or(1);
    let end = if ours.ends_with('\n') || theirs.ends_with('\n') { "\n" } else { "" };

    let b = Version::parse(base.trim_start_matches('\n'))?;
    let o = Version::parse(ours.trim_start_matches('\n'))?;
    let t = Version::parse(theirs.trim_start_matches('\n'))?;
    if [&b, &o, &t].iter().all(|v| v.lines.iter().all(|l| l.item.is_none())) {
        return None;
    }
    let (moved_o, moved_t) = (o.moved(&b), t.moved(&b));

    // Other text belongs where it was written: it may change on one side, as
    // long as the other side didn't move things around it.
    let (text_o, text_t) = (o.other_lines() != b.other_lines(), t.other_lines() != b.other_lines());
    if (text_o && text_t) || (text_o && !moved_t.is_empty()) || (text_t && !moved_o.is_empty()) {
        return None;
    }

    // An item gone from both sides while both wrote new ones may be one item
    // reworded in two ways.
    let added = |v: &Version, other: &Version| {
        v.lines.iter().any(|l| l.item.is_some() && !b.at.contains_key(&l.key) && !other.at.contains_key(&l.key))
    };
    let gone = b.lines.iter().any(|l| l.item.is_some() && !o.at.contains_key(&l.key) && !t.at.contains_key(&l.key));
    if gone && added(&o, &t) && added(&t, &o) {
        return None;
    }

    // Start from our lines, without what they deleted or moved.
    let mut out: Vec<Line> = Vec::new();
    for l in &o.lines {
        let (in_b, in_t) = (b.get(&l.key), t.get(&l.key));
        match (in_b, in_t) {
            (Some(was), None) if was == l || was.same_but_reminder(l) => {}
            (Some(_), None) => return None, // deleted there, changed here
            _ if moved_t.contains(l.key.as_str()) && !moved_o.contains(l.key.as_str()) => {}
            _ => out.push(l.clone()),
        }
    }
    // Then put in what they added or moved, after the line it follows there.
    let parents_t = t.parents();
    for (i, l) in t.lines.iter().enumerate() {
        match (b.get(&l.key), o.get(&l.key)) {
            (Some(was), None) if was == l || was.same_but_reminder(l) => continue,
            (Some(_), None) => return None, // deleted here, changed there
            _ => {}
        }
        if out.iter().any(|x| x.key == l.key) {
            continue;
        }
        let parent = parents_t.get(l.key.as_str()).copied().flatten();
        let nested = l.depth().unwrap_or(0) > 0;
        let after = t.lines[..i].iter().rev().find_map(|p| {
            let key = p.key.as_str();
            // A line we moved is no guide to the place, except inside its own sub-list.
            let family = nested && (parent == Some(key) || parents_t.get(key).copied().flatten() == parent);
            if moved_o.contains(key) && !family {
                return None;
            }
            out.iter().position(|x| x.key == p.key)
        });
        let mut at = after.map_or(0, |p| p + 1);
        // Not between an item and its sub-items.
        if let Some(d) = after.and_then(|p| out[p].depth()).filter(|d| *d >= 0 && l.depth().unwrap_or(0) <= *d) {
            while out.get(at).and_then(Line::depth).is_some_and(|x| x > d) {
                at += 1;
            }
        }
        out.insert(at, l.clone());
    }
    for l in &mut out {
        if let (Some(x), Some(y)) = (o.get(&l.key), t.get(&l.key)) {
            if let (Some(ours), Some(theirs)) = (&x.item, &y.item) {
                let item = merge_item(b.get(&l.key).and_then(|z| z.item.as_ref()), ours, theirs)?;
                if item.checked.is_some() && remind::of_item(&l.text) != item.remind {
                    l.text = remind::with(&l.text, item.remind);
                }
                l.item = Some(item);
            }
        }
    }

    // Every line must still be under the item or heading it was put under.
    let text = out.iter().map(Line::write).collect::<Vec<_>>().join("\n");
    let merged = Version::parse(&text)?;
    let (pb, po) = (b.parents(), o.parents());
    for (key, parent) in merged.parents() {
        let want = match (pb.get(key), po.get(key), parents_t.get(key)) {
            (was, Some(x), Some(y)) => pick(was, x, y)?,
            (_, Some(x), None) | (_, None, Some(x)) => *x,
            (_, None, None) => return None,
        };
        if want != parent {
            return None;
        }
    }
    let end = if out.is_empty() { "" } else { end };
    Some(format!("{}{text}{end}", "\n".repeat(blank)))
}
