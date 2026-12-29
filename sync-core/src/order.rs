//! The board's card order, the same on every device.
//!
//! Each note has a key, and the board shows higher keys first. The key is when
//! the note was last edited (its `updated:`), so an edited note goes to the
//! top. A card placed by hand gets an `order:` in its frontmatter, a key
//! between those of its new neighbors, until the note is edited again. Being in
//! the note, it syncs like the rest of it.

use chrono::{Local, NaiveDateTime, TimeZone};
use std::cmp::Ordering;

/// How far apart cards are placed at an end of the board (1 s).
const STEP: i64 = 1000;

/// A note's key: its `order:`, else its `updated:` (this device's local time),
/// else when the file changed, in milliseconds.
pub fn board_key(order: Option<&str>, updated: Option<&str>, modified: i64) -> i64 {
    let time = |s: &str| {
        let s = s.trim().trim_matches(['"', '\'']).replacen('T', " ", 1);
        let part = |n: usize, format| NaiveDateTime::parse_from_str(s.get(..n)?, format).ok();
        let t = part(19, "%Y-%m-%d %H:%M:%S").or_else(|| part(16, "%Y-%m-%d %H:%M"))?;
        Local.from_local_datetime(&t).earliest().map(|t| t.timestamp_millis())
    };
    order.and_then(|o| o.trim().parse().ok()).or_else(|| updated.and_then(time)).unwrap_or(modified)
}

/// Board order of two notes: the higher key first, then by name.
pub fn compare(a: (&str, i64), b: (&str, i64)) -> Ordering {
    b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0))
}

/// New keys that make the board show `cards` (name, key) in this order. Changes
/// as few notes as possible: usually only the one that was moved. Returns each
/// changed card's place in `cards` with its new key.
pub fn arrange(cards: &[(String, i64)]) -> Vec<(usize, i64)> {
    let n = cards.len();
    let before = |a: (&str, i64), b: (&str, i64)| compare(a, b) == Ordering::Less;
    let card = |i: usize, keys: &[i64]| (cards[i].0.as_str(), keys[i]);
    let mut keys: Vec<i64> = cards.iter().map(|c| c.1).collect();

    // The longest run of cards already in order keeps its keys.
    let mut len = vec![1usize; n];
    let mut prev = vec![None; n];
    for i in 0..n {
        for j in 0..i {
            if len[j] + 1 > len[i] && before(card(j, &keys), card(i, &keys)) {
                len[i] = len[j] + 1;
                prev[i] = Some(j);
            }
        }
    }
    let mut kept = vec![false; n];
    let mut at = (0..n).max_by_key(|&i| (len[i], i));
    while let Some(i) = at {
        kept[i] = true;
        at = prev[i];
    }

    // The others go between their kept neighbors.
    let mut i = 0;
    while i < n {
        if kept[i] {
            i += 1;
            continue;
        }
        let end = (i..n).find(|&j| kept[j]).unwrap_or(n);
        let count = (end - i) as i64;
        let above = i.checked_sub(1).map(|j| keys[j]);
        let below = (end < n).then(|| keys[end]);
        for (k, key) in keys[i..end].iter_mut().enumerate() {
            let k = k as i64 + 1;
            *key = match (above, below) {
                (Some(a), Some(b)) => a - ((a - b) as i128 * k as i128 / (count + 1) as i128) as i64,
                (None, Some(b)) => b + STEP * (count + 1 - k),
                (Some(a), None) => a - STEP * k,
                (None, None) => *key,
            };
        }
        i = end;
    }
    // Where there was no room between two keys, move the ones above up a little.
    for i in (0..n.saturating_sub(1)).rev() {
        if !before(card(i, &keys), card(i + 1, &keys)) {
            keys[i] = keys[i + 1] + 1;
        }
    }
    (0..n).filter(|&i| keys[i] != cards[i].1).map(|i| (i, keys[i])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards(list: &[(&str, i64)]) -> Vec<(String, i64)> {
        list.iter().map(|(n, k)| (n.to_string(), *k)).collect()
    }

    /// Applies `arrange`, checks that sorting gives the wanted order, and returns the names changed.
    fn moved(list: &[(&str, i64)]) -> Vec<String> {
        let mut c = cards(list);
        let changes = arrange(&c);
        for (i, k) in &changes {
            c[*i].1 = *k;
        }
        let mut sorted = c.clone();
        sorted.sort_by(|a, b| compare((&a.0, a.1), (&b.0, b.1)));
        assert_eq!(sorted, c);
        changes.iter().map(|(i, _)| c[*i].0.clone()).collect()
    }

    #[test]
    fn only_the_moved_card_changes() {
        assert_eq!(moved(&[("a", 50_000), ("b", 40_000), ("c", 30_000)]), Vec::<String>::new());
        assert_eq!(moved(&[("c", 30_000), ("a", 50_000), ("b", 40_000)]), ["c"]); // to the top
        assert_eq!(moved(&[("b", 40_000), ("c", 30_000), ("a", 50_000)]), ["a"]); // to the end
        assert_eq!(moved(&[("a", 50_000), ("d", 10_000), ("b", 40_000), ("c", 30_000)]), ["d"]); // between
    }

    #[test]
    fn a_card_on_top_stays_below_later_edits() {
        let c = cards(&[("c", 0), ("a", 60_000)]);
        assert_eq!(arrange(&c), [(0, 61_000)]);
    }

    #[test]
    fn makes_room_between_cards_edited_in_the_same_minute() {
        assert_eq!(moved(&[("a", 60_000), ("x", 0), ("b", 60_000), ("c", 60_000)]), ["a", "x"]);
        assert_eq!(moved(&[("a", 5), ("x", 9), ("b", 4), ("c", 3)]), ["x"]); // the same key as a, then by name
        // Cards with the same key that don't move are left alone.
        assert_eq!(moved(&[("x", 0), ("a", 7), ("b", 7), ("c", 7), ("d", 7)]), ["x"]);
    }

    #[test]
    fn any_order_works() {
        let mut seed = 7u64;
        for _ in 0..300 {
            let mut next = |m: u64| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) % m
            };
            let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
            let list: Vec<(&str, i64)> = names.iter().map(|n| (*n, next(6) as i64)).collect();
            let mut list = list;
            for i in (1..list.len()).rev() {
                list.swap(i, next(i as u64 + 1) as usize);
            }
            moved(&list);
        }
    }

    #[test]
    fn keys() {
        assert_eq!(board_key(Some("123"), Some("2026-12-29 10:00"), 5), 123);
        let t = Local.with_ymd_and_hms(2026, 12, 29, 10, 0, 0).unwrap().timestamp_millis();
        assert_eq!(board_key(None, Some("2026-12-29T10:00:30"), 5), t + 30_000);
        for s in ["2026-12-29 10:00", "2026-12-29 10:00:00",  "\"2026-12-29 10:00\""] {
            assert_eq!(board_key(None, Some(s), 5), t);
        }
        assert_eq!(board_key(Some(""), Some("yesterday"), 5), 5);
        assert_eq!(board_key(None, None, 5), 5);
    }
}
