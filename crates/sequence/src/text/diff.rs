//! The compile of a written text against its base: the common prefix and suffix are trimmed, and
//! the window between is one delete and one insert. Today's law diffs the window further (Myers,
//! `DIFF_HUNKS`); a typed keystroke is one hunk either way, which is all slice 1 writes.

use crate::text::op::Change;

pub struct Diff;

impl Diff {
    /// Walked over the two strings, never copied: a keystroke in a large text costs one scan
    /// and no allocation of its size.
    #[must_use]
    pub fn changes(base: &str, written: &str) -> Vec<Change> {
        let prefix = base
            .chars()
            .zip(written.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let old = base.chars().count();
        let new = written.chars().count();
        let suffix = base
            .chars()
            .rev()
            .zip(written.chars().rev())
            .take((old - prefix).min(new - prefix))
            .take_while(|(a, b)| a == b)
            .count();
        let rank = u32::try_from(prefix).unwrap_or(u32::MAX);
        let removed = old - prefix - suffix;
        let mut changes = Vec::new();
        if removed > 0 {
            changes.push(Change::Delete {
                rank,
                len: u32::try_from(removed).unwrap_or(u32::MAX),
            });
        }
        if new - suffix > prefix {
            changes.push(Change::Insert {
                rank,
                text: written
                    .chars()
                    .skip(prefix)
                    .take(new - suffix - prefix)
                    .collect(),
            });
        }
        changes
    }

    /// The text `changes`' deletes take from `base`, in order, each against the state the
    /// changes before it left.
    #[must_use]
    pub fn removed(base: &str, changes: &[Change]) -> String {
        let byte = |text: &str, at: u32| {
            text.char_indices()
                .nth(at as usize)
                .map_or(text.len(), |(byte, _)| byte)
        };
        // A diff's changes: one delete, and an insert after it, both at its rank.
        if let [Change::Delete { rank, len }, ..] = changes {
            if changes[1..]
                .iter()
                .all(|change| matches!(change, Change::Insert { .. }))
            {
                let from = byte(base, *rank);
                let to = from + byte(&base[from..], *len);
                return base[from..to].to_owned();
            }
        }
        let mut text = base.to_owned();
        let mut removed = String::new();
        for change in changes {
            match change {
                Change::Delete { rank, len } => {
                    let from = byte(&text, *rank);
                    let to = from + byte(&text[from..], *len);
                    removed.push_str(&text[from..to]);
                    text.replace_range(from..to, "");
                }
                Change::Insert {
                    rank,
                    text: inserted,
                } => {
                    let at = byte(&text, *rank);
                    text.insert_str(at, inserted);
                }
            }
        }
        removed
    }
}
