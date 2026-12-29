//! Three-way merge for sticky notes. Frontmatter is merged key by key (when
//! both sides changed a key, the side with the later `updated:` wins), the body
//! line by line, or item by item where lists need it. A body conflict returns
//! `None`: the caller keeps both versions.

use crate::{checklist, remind};
use std::collections::HashMap;

/// Splits `---\n...\n---\n` frontmatter from the body. No frontmatter gives
/// an empty list.
fn split(text: &str) -> (Vec<(String, String)>, &str, bool) {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return (Vec::new(), text, false);
    };
    let mut offset = text.len() - rest.len();
    let mut blocks: Vec<(String, String)> = Vec::new();
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare == "---" {
            return (blocks, &text[offset..], true);
        }
        let starts_key = !line.starts_with([' ', '\t', '-', '#']) && bare.contains(':');
        match (starts_key, blocks.last_mut()) {
            (false, Some(last)) => last.1.push_str(line),
            _ => {
                let key = if starts_key { bare.split(':').next().unwrap().trim().to_string() } else { String::new() };
                blocks.push((key, line.to_string()));
            }
        }
    }
    // An unterminated block is not frontmatter.
    (Vec::new(), text, false)
}

fn get<'a>(blocks: &'a [(String, String)], key: &str) -> Option<&'a str> {
    blocks.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn updated(blocks: &[(String, String)]) -> String {
    get(blocks, "updated").map(|l| l.split_once(':').map(|x| x.1).unwrap_or("").trim().to_string()).unwrap_or_default()
}

/// A whole note's reminder changed on both sides, merged like an item's.
/// `None` when one of them can't be read as a time.
fn reminder_line(base: Option<&str>, ours: Option<&str>, theirs: Option<&str>) -> Option<String> {
    let at = |line: Option<&str>| match line {
        Some(l) => l.split_once(':').and_then(|(_, v)| remind::parse_time(v)).map(Some),
        None => Some(None),
    };
    let at = remind::merge(at(base).flatten(), at(ours)?, at(theirs)?)?;
    Some(format!("{}: {}\n", remind::KEY, remind::format_time(at)))
}

fn merge_frontmatter(
    base: &[(String, String)],
    ours: &[(String, String)],
    theirs: &[(String, String)],
) -> Vec<(String, String)> {
    let theirs_wins = updated(theirs) >= updated(ours);
    let mut keys: Vec<&str> = Vec::new();
    for (k, _) in ours.iter().chain(theirs.iter()) {
        if !keys.contains(&k.as_str()) {
            keys.push(k);
        }
    }
    let mut out = Vec::new();
    for k in keys {
        let (b, o, t) = (get(base, k), get(ours, k), get(theirs, k));
        let pick = if o == t {
            o
        } else if o == b {
            t
        } else if t == b {
            o
        } else if let Some(at) = (k == remind::KEY).then(|| reminder_line(b, o, t)).flatten() {
            out.push((k.to_string(), at));
            continue;
        } else if theirs_wins {
            t
        } else {
            o
        };
        if let Some(v) = pick {
            out.push((k.to_string(), v.to_string()));
        }
    }
    out
}

/// Merges two edits of a note's text without its frontmatter. `None` means the
/// edits overlap and both versions should be kept.
pub fn merge_body(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if ours == theirs || theirs == base {
        return Some(ours.to_string());
    }
    if ours == base {
        return Some(theirs.to_string());
    }
    // One new row renumbers all below it, so numbers are left out of the merge.
    if let (Some(b), Some(o), Some(t)) = (checklist::unnumber(base), checklist::unnumber(ours), checklist::unnumber(theirs)) {
        return merge_text(&b, &o, &t).map(|m| checklist::number(&m));
    }
    merge_text(base, ours, theirs)
}

fn merge_text(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let by_item = || checklist::merge(base, ours, theirs);
    let lines = diffy::merge(base, ours, theirs).ok();
    let found = lines.as_deref().map_or(Moved::Well, |m| moved(base, ours, theirs, m));
    if [base, ours, theirs].into_iter().any(checklist::has_tasks) || found != Moved::Well {
        by_item().or(lines.filter(|_| found != Moved::Doubled))
    } else {
        lines.or_else(by_item)
    }
}

/// What a line merge, which knows no moves, did to lines that were moved.
#[derive(PartialEq)]
enum Moved {
    Well,
    /// A line deleted on one side is back, because the other side moved it.
    Revived,
    /// A line moved on both sides is in both places.
    Doubled,
}

fn moved(base: &str, ours: &str, theirs: &str, merged: &str) -> Moved {
    fn count(body: &str) -> HashMap<&str, usize> {
        let mut n = HashMap::new();
        for text in body.lines().map(checklist::text_of).filter(|t| !t.is_empty()) {
            *n.entry(text).or_default() += 1;
        }
        n
    }
    let (b, o, t) = (count(base), count(ours), count(theirs));
    let mut out = Moved::Well;
    for (text, n) in count(merged) {
        let was = b.get(text).copied().unwrap_or(0);
        let (x, y) = (o.get(text).copied().unwrap_or(0), t.get(text).copied().unwrap_or(0));
        if n > was && was > 0 && x == was && y == was {
            return Moved::Doubled;
        }
        if n > x.min(y) && x.min(y) < was && x.max(y) == was {
            out = Moved::Revived;
        }
    }
    out
}

/// Merges two edits of `base`. `None` means the body edits overlap.
pub fn merge_note(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if ours == theirs {
        return Some(ours.to_string());
    }
    if ours == base {
        return Some(theirs.to_string());
    }
    if theirs == base {
        return Some(ours.to_string());
    }
    let (fb, bb, _) = split(base);
    let (fo, bo, ho) = split(ours);
    let (ft, bt, ht) = split(theirs);
    let body = merge_body(bb, bo, bt)?;
    if !ho && !ht {
        return Some(body);
    }
    Some(join(merge_frontmatter(&fb, &fo, &ft), &body))
}

/// For two versions without a common base (a first sync, say): when they say
/// the same and differ only in frontmatter, that is merged and nobody needs a
/// second copy. `None` when the text differs.
pub fn merge_without_base(ours: &str, theirs: &str) -> Option<String> {
    let (fo, bo, _) = split(ours);
    let (ft, bt, _) = split(theirs);
    if bo.trim_start_matches('\n').trim_end() != bt.trim_start_matches('\n').trim_end() {
        return None;
    }
    let fm = merge_frontmatter(&[], &fo, &ft);
    Some(if fm.is_empty() { bt.to_string() } else { join(fm, bt) })
}

fn join(fm: Vec<(String, String)>, body: &str) -> String {
    let mut out = String::from("---\n");
    for (_, v) in fm {
        out.push_str(&v);
        if !v.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str("---\n");
    out.push_str(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(color: &str, updated: &str, body: &str) -> String {
        format!("---\ncolor: {color}\ncssclasses: [sticky, sticky-{color}]\ncreated: 2026-12-17 18:02\nupdated: {updated}\ntags: [sticky]\n---\n{body}")
    }

    #[test]
    fn edits_on_different_lines_merge() {
        let base = note("yellow", "2026-12-17 18:05", "# Shop\n- [ ] milk\n- [ ] eggs\n- [ ] bread\n");
        let ours = note("yellow", "2026-12-18 09:00", "# Shop\n- [x] milk\n- [ ] eggs\n- [ ] bread\n");
        let theirs = note("yellow", "2026-12-18 09:01", "# Shop\n- [ ] milk\n- [ ] eggs\n- [ ] bread\n- [ ] tea\n");
        let m = merge_note(&base, &ours, &theirs).unwrap();
        assert_eq!(m, note("yellow", "2026-12-18 09:01", "# Shop\n- [x] milk\n- [ ] eggs\n- [ ] bread\n- [ ] tea\n"));
    }

    #[test]
    fn frontmatter_merges_by_key() {
        let base = note("yellow", "1", "a\n");
        // ours recolors, theirs pins and edits the body
        let ours = note("blue", "2", "a\n").replace("sticky-yellow", "sticky-blue");
        let theirs = note("yellow", "3", "a\nb\n").replace("tags:", "pinned: true\ntags:");
        let m = merge_note(&base, &ours, &theirs).unwrap();
        assert!(m.contains("color: blue\n"));
        assert!(m.contains("sticky-blue"));
        assert!(m.contains("pinned: true\n"));
        assert!(m.contains("updated: 3\n"));
        assert!(m.ends_with("---\na\nb\n"));
    }

    #[test]
    fn same_line_edits_conflict() {
        let base = note("yellow", "1", "hello\n");
        let ours = note("yellow", "2", "hello there\n");
        let theirs = note("yellow", "3", "hello world\n");
        assert_eq!(merge_note(&base, &ours, &theirs), None);
    }

    #[test]
    fn keeps_unknown_keys_and_multiline_values() {
        let base = "---\naliases:\n  - a\ncolor: yellow\n---\nx\n";
        let ours = "---\naliases:\n  - a\n  - b\ncolor: yellow\n---\nx\n";
        let theirs = "---\naliases:\n  - a\ncolor: pink\n---\nx\ny\n";
        let m = merge_note(base, ours, theirs).unwrap();
        assert_eq!(m, "---\naliases:\n  - a\n  - b\ncolor: pink\n---\nx\ny\n");
    }

    #[test]
    fn notes_without_frontmatter() {
        assert_eq!(merge_note("a\nb\nc\n", "A\nb\nc\n", "a\nb\nC\n").as_deref(), Some("A\nb\nC\n"));
    }

    const LIST: &str = "- [ ] one\n- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n";

    #[test]
    fn ticks_on_neighbouring_items_merge() {
        let ours = LIST.replace("[ ] one", "[x] one");
        let theirs = LIST.replace("[ ] two", "[x] two");
        let want = "- [x] one\n- [x] two\n- [ ] three\n- [ ] four\n- [ ] five\n";
        assert_eq!(merge_note(LIST, &ours, &theirs).as_deref(), Some(want));
    }

    #[test]
    fn ticks_that_move_items_to_the_end_merge() {
        let ours = "- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n- [x] one\n";
        let theirs = "- [ ] one\n- [ ] two\n- [ ] three\n- [ ] five\n- [x] four\n";
        let want = "- [ ] two\n- [ ] three\n- [ ] five\n- [x] four\n- [x] one\n";
        assert_eq!(merge_note(LIST, ours, theirs).as_deref(), Some(want));
    }

    #[test]
    fn different_items_added_at_the_end_are_both_kept() {
        let m = merge_note(LIST, &format!("{LIST}- [ ] tea\n"), &format!("{LIST}- [ ] jam\n")).unwrap();
        assert_eq!(m, format!("{LIST}- [ ] jam\n- [ ] tea\n"));
    }

    #[test]
    fn an_item_moved_on_both_sides_is_not_doubled() {
        let ours = "- [ ] two\n- [ ] three\n- [ ] one\n- [ ] four\n- [ ] five\n";
        let theirs = "- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n- [x] one\n";
        let m = merge_note(LIST, ours, theirs).unwrap();
        assert_eq!(m, "- [ ] two\n- [ ] three\n- [x] one\n- [ ] four\n- [ ] five\n");
    }

    #[test]
    fn a_reworded_item_merges_with_a_tick_elsewhere() {
        let ours = LIST.replace("two", "two pints");
        let theirs = "- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n- [x] one\n";
        for m in [merge_note(LIST, &ours, theirs).unwrap(), merge_note(LIST, theirs, &ours).unwrap()] {
            assert_eq!(m, "- [ ] two pints\n- [ ] three\n- [ ] four\n- [ ] five\n- [x] one\n");
        }
    }

    #[test]
    fn an_edit_is_never_dropped_for_a_tick_or_a_delete() {
        // The same item reworded two ways, reworded and ticked, deleted and ticked.
        let reworded = LIST.replace("two", "two pints");
        assert_eq!(merge_note(LIST, &reworded, &LIST.replace("two", "two loaves")), None);
        assert_eq!(merge_note(LIST, &reworded, &LIST.replace("[ ] two", "[x] two")), None);
        assert_eq!(merge_note(LIST, &LIST.replace("- [ ] two\n", ""), &LIST.replace("[ ] two", "[x] two")), None);
    }

    #[test]
    fn a_new_sub_item_never_ends_up_under_another_item() {
        let base = "- [ ] shop\n  - [ ] milk\n- [ ] work\n- [ ] home\n";
        let ours = "- [ ] shop\n  - [ ] milk\n  - [ ] eggs\n- [ ] work\n- [ ] home\n";
        let theirs = "- [ ] work\n- [ ] home\n- [x] shop\n  - [ ] milk\n";
        for m in [merge_note(base, ours, theirs), merge_note(base, theirs, ours)].into_iter().flatten() {
            assert_eq!(m, "- [ ] work\n- [ ] home\n- [x] shop\n  - [ ] milk\n  - [ ] eggs\n");
        }
    }

    #[test]
    fn text_around_a_list_survives_a_list_merge() {
        let base = "# Shop\n- [ ] milk\n- [ ] eggs\n\nCall mum\n";
        let ours = "# Shop\n- [ ] eggs\n- [x] milk\n\nCall mum\n";
        let theirs = "# Shop\n- [ ] milk\n- [x] eggs\n\nCall mum\n";
        assert_eq!(merge_note(base, ours, theirs).unwrap(), "# Shop\n- [x] eggs\n- [x] milk\n\nCall mum\n");
    }

    const STEPS: &str = "Plan\n1. one\n2. two\n3. three\n4. four\n";

    #[test]
    fn numbered_lists_merge_and_stay_numbered() {
        // A row added on top on one side, one at the end on the other.
        let ours = "Plan\n1. zero\n2. one\n3. two\n4. three\n5. four\n";
        let theirs = "Plan\n1. one\n2. two\n3. three\n4. four\n5. five\n";
        let want = "Plan\n1. zero\n2. one\n3. two\n4. three\n5. four\n6. five\n";
        assert_eq!(merge_note(STEPS, ours, theirs).as_deref(), Some(want));
        assert_eq!(merge_note(STEPS, theirs, ours).as_deref(), Some(want));
        // The first row deleted, another reworded.
        let ours = "Plan\n1. two\n2. three\n3. four\n";
        let theirs = STEPS.replace("four", "for");
        assert_eq!(merge_note(STEPS, ours, &theirs).as_deref(), Some("Plan\n1. two\n2. three\n3. for\n"));
    }

    #[test]
    fn numbers_typed_by_hand_are_left_alone() {
        let base = "1. a\n1. b\n1. c\n\nx\n";
        let m = merge_note(base, &base.replace("x", "y"), &base.replace("1. a", "1. aa")).unwrap();
        assert_eq!(m, "1. aa\n1. b\n1. c\n\ny\n");
    }

    #[test]
    fn a_row_dragged_on_both_sides_is_not_doubled() {
        let base = "- one\n- two\n- three\n- four\n- five\n";
        let ours = "- two\n- three\n- one\n- four\n- five\n";
        let theirs = "- two\n- three\n- four\n- five\n- one\n";
        assert_eq!(merge_note(base, ours, theirs).as_deref(), Some(ours));
        // Plain lines: better two copies of the note than one with the line twice.
        let plain = |s: &str| s.replace("- ", "");
        assert_eq!(merge_note(&plain(base), &plain(ours), &plain(theirs)), None);
    }

    #[test]
    fn dragging_one_row_and_ticking_another_merge() {
        let ours = "- [ ] two\n- [ ] three\n- [ ] four\n- [ ] one\n- [ ] five\n";
        let theirs = LIST.replace("[ ] four", "[x] four");
        let want = "- [ ] two\n- [ ] three\n- [x] four\n- [ ] one\n- [ ] five\n";
        assert_eq!(merge_note(LIST, ours, &theirs).as_deref(), Some(want));
    }

    /// Rows of any kind of list added, deleted and dragged on two sides:
    /// whatever merges has each row once.
    #[test]
    fn random_moves_lose_and_double_nothing() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut below = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for (kind, least) in [("- ", 15_000), ("1. ", 15_000), ("- [ ] ", 15_000), ("", 5_000)] {
            let text = |l: &[String]| checklist::number(&l.iter().map(|t| format!("{kind}{t}\n")).collect::<String>());
            let mut merged = 0;
            for round in 0..20_000 {
                let base: Vec<String> = (0..1 + below(6)).map(|i| format!("row {i}")).collect();
                let mut side = |name: &str| {
                    let mut l = base.clone();
                    for e in 0..1 + below(2) {
                        let at = below(l.len() + 1);
                        match below(4) {
                            0 => l.insert(at, format!("{name} {e}")),
                            1 if at < l.len() => drop(l.remove(at)),
                            _ if at < l.len() => {
                                let row = l.remove(at);
                                l.insert(below(l.len() + 1), row);
                            }
                            _ => {}
                        }
                    }
                    l
                };
                let (ours, theirs) = (side("ours"), side("theirs"));
                let (b, o, t) = (text(&base), text(&ours), text(&theirs));
                let Some(m) = merge_note(&b, &o, &t) else { continue };
                merged += 1;
                let mut want: Vec<&String> = base.iter().filter(|r| ours.contains(r) && theirs.contains(r)).collect();
                want.extend(ours.iter().chain(&theirs).filter(|r| !base.contains(r)));
                want.sort();
                let mut got: Vec<&str> = m.lines().map(checklist::text_of).collect();
                got.sort();
                // Plain text that one side deleted and the other moved is kept, to be safe.
                if kind.is_empty() {
                    got.retain(|r| want.iter().any(|w| w == r) || !base.iter().any(|b| b == r));
                }
                assert_eq!(got, want, "round {round}\n{b}--\n{o}--\n{t}--\n{m}");
                assert_eq!(checklist::number(&m), m);
            }
            assert!(merged >= least, "{kind:?}: only {merged} of 20000 merged");
        }
    }

    const TIMED: &str = "- [ ] one\n- [ ] two ⏰ 2026-12-30 18:00\n- [ ] three\n";

    #[test]
    fn stopping_a_reminder_merges_with_a_tick_and_a_move() {
        let stopped = "- [ ] one\n- [ ] two\n- [ ] three\n";
        let ticked = "- [ ] two ⏰ 2026-12-30 18:00\n- [ ] three\n- [x] one\n";
        for m in [merge_note(TIMED, stopped, ticked).unwrap(), merge_note(TIMED, ticked, stopped).unwrap()] {
            assert_eq!(m, "- [ ] two\n- [ ] three\n- [x] one\n");
        }
        // The item itself is moved and ticked on the other device.
        let moved = "- [ ] one\n- [ ] three\n- [x] two ⏰ 2026-12-30 18:00\n";
        for m in [merge_note(TIMED, stopped, moved).unwrap(), merge_note(TIMED, moved, stopped).unwrap()] {
            assert_eq!(m, "- [ ] one\n- [ ] three\n- [x] two\n");
        }
    }

    #[test]
    fn a_reminder_changed_on_both_sides_rings_at_the_later_time() {
        let at = |t: &str| TIMED.replace("18:00", t);
        let stopped = TIMED.replace(" ⏰ 2026-12-30 18:00", "");
        for (a, b, want) in [(at("18:10"), at("19:00"), at("19:00")), (stopped.clone(), at("18:10"), at("18:10")), (stopped.clone(), stopped.clone(), stopped)] {
            assert_eq!(merge_note(TIMED, &a, &b).unwrap(), want);
            assert_eq!(merge_note(TIMED, &b, &a).unwrap(), want);
        }
    }

    #[test]
    fn deleting_an_item_beats_stopping_its_reminder() {
        let deleted = "- [ ] one\n- [ ] three\n";
        for other in [TIMED.replace(" ⏰ 2026-12-30 18:00", ""), TIMED.replace("18:00", "18:10")] {
            assert_eq!(merge_note(TIMED, deleted, &other).as_deref(), Some(deleted));
            assert_eq!(merge_note(TIMED, &other, deleted).as_deref(), Some(deleted));
        }
        // A reminder just set on the item is a new wish, so that isn't dropped silently.
        assert_eq!(merge_note(LIST, &LIST.replace("- [ ] two\n", ""), &LIST.replace("two", "two ⏰ 2026-12-30 18:00")), None);
    }

    #[test]
    fn a_notes_reminder_merges_like_an_items() {
        let with = |r: &str, updated: &str| note("yellow", updated, "a\n").replace("tags:", &format!("{r}tags:"));
        let base = with("reminder: 2026-12-30 18:00\n", "1");
        let snoozed = with("reminder: 2026-12-30T18:10:00\n", "2");
        let stopped = with("", "3");
        for m in [merge_note(&base, &snoozed, &stopped).unwrap(), merge_note(&base, &stopped, &snoozed).unwrap()] {
            assert!(m.contains("\nreminder: 2026-12-30 18:10\n"), "{m}");
        }
        let recolored = with("reminder: 2026-12-30 18:00\n", "4").replace("yellow", "blue");
        let m = merge_note(&base, &stopped, &recolored).unwrap();
        assert!(!m.contains("reminder") && m.contains("color: blue"), "{m}");
    }

    /// Random edits of a list on two sides: whatever merges keeps every tick,
    /// addition and deletion, once each.
    #[test]
    fn random_checklist_edits_lose_nothing() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        type List = Vec<(String, bool)>;
        let text = |l: &List| l.iter().map(|(t, d)| format!("- [{}] {t}\n", if *d { 'x' } else { ' ' })).collect::<String>();
        let mut merged = 0;
        for round in 0..20_000 {
            let base: List = (0..1 + below(6)).map(|i| (format!("item {i}"), below(3) == 0)).collect();
            let mut side = |name: &str| {
                let mut l = base.clone();
                for e in 0..1 + below(3) {
                    let at = below(l.len() + 1);
                    match below(4) {
                        0 => l.insert(at, (format!("{name} {e}"), false)),
                        1 if at < l.len() => drop(l.remove(at)),
                        // Tick or untick, and move to the end like the apps do.
                        _ if at < l.len() => {
                            let (t, d) = l.remove(at);
                            l.push((t, !d));
                        }
                        _ => {}
                    }
                }
                l
            };
            let (ours, theirs) = (side("ours"), side("theirs"));
            let (b, o, t) = (text(&base), text(&ours), text(&theirs));
            let Some(m) = merge_note(&b, &o, &t) else { continue };
            merged += 1;
            let ctx = format!("round {round}\n{b}--\n{o}--\n{t}--\n{m}");
            let find = |l: &List, k: &str| l.iter().find(|(t, _)| t == k).map(|(_, d)| *d);
            let mut names: Vec<&String> = base.iter().chain(&ours).chain(&theirs).map(|(t, _)| t).collect();
            names.sort();
            names.dedup();
            for k in names {
                let (was, x, y) = (find(&base, k), find(&ours, k), find(&theirs, k));
                let mut want = if x == was { y } else { x };
                // Deleted on one side and ticked on the other: the tick wins.
                if was.is_some() && x != y && x != was && y != was {
                    want = x.or(y);
                }
                let got: Vec<&str> = m.lines().filter(|l| l[6..] == **k).collect();
                assert_eq!(got.len(), want.is_some() as usize, "{k}: {ctx}");
                if let Some(d) = want {
                    assert_eq!(got[0].starts_with("- [x]"), d, "{k}: {ctx}");
                }
            }
        }
        assert!(merged > 15_000, "only {merged} of 20000 merged");
    }
}
