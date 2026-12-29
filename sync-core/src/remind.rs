//! Reminders, as they are written in the notes.
//!
//! - On a checklist item: `- [ ] Call mum ⏰ 2026-12-30 18:00`. Obsidian shows
//!   it as it is, and its Reminder and Tasks plugins use the same form.
//! - On a whole note: `reminder: 2026-12-30 18:00` in the frontmatter.
//!
//! The time is the clock's time wherever the device is. Stopping a reminder
//! takes it out of the note and snoozing changes its time, so both reach other
//! devices like any other edit; a device alerts for what its notes still say.

use std::ops::Range;

pub use chrono::NaiveDateTime;

const BELL: char = '⏰';
/// Asks for the colorful form of the character before it; some keyboards add it.
const EMOJI_STYLE: char = '\u{fe0f}';
/// The frontmatter key of a whole note's reminder.
pub const KEY: &str = "reminder";

/// Reads `2026-12-30 18:00`, also as Obsidian's date-and-time property
/// (`2026-12-30T18:00:00`) and in quotes.
pub fn parse_time(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim().trim_matches(['"', '\'']).replacen('T', " ", 1);
    ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S"].iter().find_map(|f| NaiveDateTime::parse_from_str(&s, f).ok())
}

pub fn format_time(at: NaiveDateTime) -> String {
    at.format("%Y-%m-%d %H:%M").to_string()
}

/// The first reminder in an item's text: where it is, with the spaces before it, and its time.
fn find(text: &str) -> Option<(Range<usize>, NaiveDateTime)> {
    text.match_indices(BELL).find_map(|(i, bell)| {
        let rest = &text[i + bell.len()..];
        let rest = rest.strip_prefix(EMOJI_STYLE).unwrap_or(rest).trim_start_matches(' ');
        let at = rest.get(..16)?; // the length of "2026-12-30 18:00"
        if rest[16..].starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let time = NaiveDateTime::parse_from_str(&at.replacen('T', " ", 1), "%Y-%m-%d %H:%M").ok()?;
        let start = text[..i].trim_end_matches(' ').len();
        Some((start..text.len() - rest.len() + 16, time))
    })
}

/// The reminder in a checklist item's text.
pub fn of_item(text: &str) -> Option<NaiveDateTime> {
    find(text).map(|(_, at)| at)
}

/// An item's text without its reminder.
pub fn strip(text: &str) -> String {
    match find(text) {
        Some((r, _)) => format!("{}{}", &text[..r.start], &text[r.end..]),
        None => text.to_string(),
    }
}

/// An item's text with its reminder set, changed or (`None`) removed.
pub fn with(text: &str, at: Option<NaiveDateTime>) -> String {
    let Some(at) = at else { return strip(text) };
    let new = format!(" {BELL} {}", format_time(at));
    match find(text) {
        Some((r, _)) => format!("{}{new}{}", &text[..r.start], &text[r.end..]),
        None => format!("{}{new}", text.trim_end()),
    }
}

/// Two devices' versions of one reminder. One changed on both sides rings at
/// the later time, and a snooze beats a stop: rather once too often than never.
pub(crate) fn merge(base: Option<NaiveDateTime>, ours: Option<NaiveDateTime>, theirs: Option<NaiveDateTime>) -> Option<NaiveDateTime> {
    if ours == base {
        theirs
    } else if theirs == base {
        ours
    } else {
        ours.max(theirs)
    }
}

/// A checklist item with a reminder.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The item's text without the reminder, which is what it is known by.
    pub text: String,
    pub done: bool,
    pub at: NaiveDateTime,
}

/// Every checklist item with a reminder in a note's body.
pub fn items(body: &str) -> Vec<Item> {
    let item = |line| {
        let (task, text) = crate::checklist::parse_task(line)?;
        Some(Item { text: strip(text), done: task.checked == Some(true), at: of_item(text)? })
    };
    body.lines().filter_map(item).collect()
}

/// Changes the reminder of the item `text` that is set to `was`, and ticks the
/// item too when `tick`. `None` when there is no such item any more.
pub fn change_item(body: &str, text: &str, was: Option<NaiveDateTime>, to: Option<NaiveDateTime>, tick: bool) -> Option<String> {
    let mut lines: Vec<String> = body.split('\n').map(String::from).collect();
    let line = lines.iter_mut().find(|l| {
        crate::checklist::parse_task(l).is_some_and(|(_, t)| of_item(t) == was && strip(t) == text)
    })?;
    let (_, old) = crate::checklist::parse_task(line)?;
    let mut head = line[..line.len() - old.len()].to_string();
    if tick {
        head = head.replacen("[ ]", "[x]", 1);
    }
    *line = format!("{head}{}", with(old, to));
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        parse_time(s).unwrap()
    }

    #[test]
    fn reads_and_writes_an_items_reminder() {
        let item = "Call mum ⏰ 2026-12-30 18:00";
        assert_eq!(of_item(item), Some(t("2026-12-30 18:00")));
        assert_eq!(strip(item), "Call mum");
        assert_eq!(with("Call mum", of_item(item)), item);
        assert_eq!(with(item, Some(t("2027-01-02 08:05"))), "Call mum ⏰ 2027-01-02 08:05");
        assert_eq!(with(item, None), "Call mum");
        // Other text around it stays, such as a due date of the Tasks plugin.
        let due = "Pay ⏰\u{fe0f}2026-12-30T18:00 📅 2026-12-31";
        assert_eq!(strip(due), "Pay 📅 2026-12-31");
        assert_eq!(with(due, Some(t("2026-12-31 09:00"))), "Pay ⏰ 2026-12-31 09:00 📅 2026-12-31");
    }

    #[test]
    fn other_text_is_no_reminder() {
        for s in ["", "⏰", "wake up ⏰ early", "⏰ 2026-12-30", "⏰ 2026-13-30 18:00", "⏰ 2026-12-30 18:001", "⏰ 2026-12-3é 18:00", "at 2026-12-30 18:00"] {
            assert_eq!(of_item(s), None, "{s}");
            assert_eq!(strip(s), s);
        }
        assert_eq!(of_item("⏰ soon ⏰ 2026-12-30 18:00"), Some(t("2026-12-30 18:00")));
    }

    #[test]
    fn reads_obsidians_property_forms() {
        for s in ["2026-12-30 18:00", " 2026-12-30T18:00", "2026-12-30T18:00:00", "\"2026-12-30 18:00\""] {
            assert_eq!(parse_time(s).map(format_time).as_deref(), Some("2026-12-30 18:00"), "{s}");
        }
        assert_eq!(parse_time("tomorrow"), None);
    }

    #[test]
    fn finds_and_changes_items_in_a_body() {
        let body = "# Today\n- [ ] milk\n  * [x] eggs ⏰ 2026-12-30 09:00\n- [ ] mum ⏰ 2026-12-30 18:00\nnot an item ⏰ 2026-12-30 18:00";
        let found = items(body);
        assert_eq!(found.iter().map(|i| (i.text.as_str(), i.done)).collect::<Vec<_>>(), [("eggs", true), ("mum", false)]);
        let at = Some(t("2026-12-30 18:00"));
        assert!(change_item(body, "mum", at, None, false).unwrap().contains("\n- [ ] mum\n"));
        assert!(change_item(body, "mum", at, None, true).unwrap().contains("\n- [x] mum\n"));
        assert!(change_item(body, "milk", None, at, false).unwrap().contains("\n- [ ] milk ⏰ 2026-12-30 18:00\n"));
        // Snoozed or stopped elsewhere meanwhile: nothing to change.
        assert_eq!(change_item(body, "mum", Some(t("2026-12-30 17:00")), None, false), None);
    }
}
