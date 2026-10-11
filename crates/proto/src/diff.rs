//! The compile of a written text against its base: the common prefix and suffix are trimmed, and
//! the window between is one delete and one insert. Today's law diffs the window further (Myers,
//! `DIFF_HUNKS`); a typed keystroke is one hunk either way, which is all slice 1 writes.

use crate::op::Change;

pub struct Diff;

impl Diff {
    #[must_use]
    pub fn changes(base: &str, written: &str) -> Vec<Change> {
        let old: Vec<char> = base.chars().collect();
        let new: Vec<char> = written.chars().collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let rank = u32::try_from(prefix).unwrap_or(u32::MAX);
        let removed = old.len() - prefix - suffix;
        let mut changes = Vec::new();
        if removed > 0 {
            changes.push(Change::Delete {
                rank,
                len: u32::try_from(removed).unwrap_or(u32::MAX),
            });
        }
        if new.len() - suffix > prefix {
            changes.push(Change::Insert {
                rank,
                text: new[prefix..new.len() - suffix].iter().collect(),
            });
        }
        changes
    }

    /// The text `changes`' deletes take from `base`, in order, each against the state the
    /// changes before it left.
    #[must_use]
    pub fn removed(base: &str, changes: &[Change]) -> String {
        let mut chars: Vec<char> = base.chars().collect();
        let mut removed = String::new();
        for change in changes {
            match change {
                Change::Delete { rank, len } => {
                    let from = (*rank as usize).min(chars.len());
                    let to = (from + *len as usize).min(chars.len());
                    removed.extend(chars.drain(from..to));
                }
                Change::Insert { rank, text } => {
                    let at = (*rank as usize).min(chars.len());
                    chars.splice(at..at, text.chars());
                }
            }
        }
        removed
    }
}
