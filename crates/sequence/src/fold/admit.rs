//! docs/spec/sync/peers.yaml, Indexed

use std::collections::BTreeMap;

use super::{Change, Fold, Judged, Ran, Refused, Stop};
use crate::chunk::fold::{self as chunked, Edited};
use crate::chunk::key::{Author, Inc, Minter, Tie, Who, author};
use crate::chunk::op::Op;
use crate::error::Error;

/// docs/spec/sync/peers.yaml, Indexed
pub(super) fn foreign(rows: &[Edited], own: u32) -> Option<String> {
    let mine = Author::device(Who::Index(own));
    rows.iter().flat_map(|row| &row.ops).find_map(|op| {
        let (kind, spans, items) = match op {
            Op::Insert { spans, .. } => ("insert", spans, &[][..]),
            Op::Put { spans, items } => ("put", spans, items.as_slice()),
            Op::Nest { spans, items, .. } => ("nest", spans, items.as_slice()),
            _ => return None,
        };
        let spanned = spans.iter().map(|span| ("span", author(&span.run)));
        let placed = items.iter().map(|item| ("item", Some(item.id.author)));
        let (what, held) = spanned
            .chain(placed)
            .find(|(_, held)| held.and_then(|held| held.resolved(&[own]).ok()) != Some(mine))?;
        Some(said(kind, what, held))
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn said(kind: &str, what: &str, held: Option<Author>) -> String {
    let Some(held) = held else {
        return format!("{kind} {what} by no author");
    };
    let who = match held.who() {
        Who::Index(index) => index.to_string(),
        Who::Named(place) => format!("name {place}"),
    };
    let minter = match held.minter() {
        Minter::Device => "device",
        Minter::Deployment => "deployment",
    };
    format!("{kind} {what} by {who}/{minter}")
}

/// docs/spec/sync/peers.yaml, Indexed
type Work<'w> =
    dyn FnMut(&mut chunked::Fold<'_>, &Change<'_>) -> Result<Option<Refused>, Error> + 'w;

/// docs/spec/sync/peers.yaml, Indexed
enum Checked {
    Passed,
    Refused(Refused),
    Unread(Vec<u32>),
}

/// docs/spec/sync/peers.yaml, Indexed
type Tables = BTreeMap<Inc, BTreeMap<u32, Tie>>;

const fn placing(op: &Op) -> bool {
    matches!(
        op,
        Op::Insert { .. } | Op::Put { .. } | Op::Nest { .. } | Op::Move { .. } | Op::Hang { .. }
    )
}

/// docs/spec/sync/peers.yaml, Indexed
fn crowds(beside: &[Inc], tables: &Tables, own: u32, tie: Tie) -> bool {
    beside.iter().any(|inc| {
        tables.get(inc).is_some_and(|table| {
            table
                .iter()
                .any(|(&index, &held)| index != own && held == tie)
        })
    })
}

/// docs/spec/sync/peers.yaml, Indexed
fn ordered<'c, 'r>(changes: &'c [Change<'r>], rows: &[Edited]) -> Vec<&'c Change<'r>> {
    rows.iter()
        .filter_map(|row| {
            changes
                .iter()
                .find(|change| std::ptr::eq(change.edited, row))
        })
        .collect()
}

impl<'a> Fold<'a> {
    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn checked(
        mut self,
        changes: &[Change<'_>],
        rows: &[Edited],
        own: u32,
        judged: Judged,
    ) -> Result<Result<Self, Ran<'a>>, Stop> {
        let checked = match judged {
            Judged::Admit { tie, .. } => self.admitted(changes, rows, own, tie)?,
            Judged::Adopt { tie } | Judged::Seeded { tie } => {
                self.collided(changes, rows, own, tie)?
            }
            Judged::None | Judged::Bytes { .. } | Judged::Held { .. } => Checked::Passed,
        };
        Ok(match checked {
            Checked::Passed => Ok(self),
            Checked::Unread(indexes) => Err(Ran::Unread(indexes)),
            Checked::Refused(refused) => Err(Ran::Refused(self, refused)),
        })
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn each(
        &mut self,
        changes: &[Change<'_>],
        rows: &[Edited],
        work: &mut Work<'_>,
    ) -> Result<Option<Refused>, Stop> {
        self.open.lacking.stop()?;
        for change in ordered(changes, rows) {
            if let Some(refused) = self
                .loaded
                .run(&change.address, &mut |fold| work(fold, change))?
            {
                return Ok(Some(refused));
            }
        }
        Ok(None)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    fn admitted(
        &mut self,
        changes: &[Change<'_>],
        rows: &[Edited],
        own: u32,
        tie: Tie,
    ) -> Result<Checked, Stop> {
        let names = [own];
        let ties = self.loaded.ties;
        let known = |index: u32| {
            ties.iter()
                .find(|(at, _)| *at == index)
                .map(|(_, held)| *held)
        };
        let mut unnamed = false;
        let mut unread: Vec<u32> = Vec::new();
        let refused = self.each(changes, rows, &mut |fold, change| {
            let mut tables = Tables::new();
            for op in &change.edited.ops {
                let places = placing(op);
                if !places && !matches!(op, Op::Ahead(_)) {
                    continue;
                }
                for span in op.spans() {
                    let beside = fold.beside(span, &names, &mut tables)?;
                    for element in span.run.iter() {
                        let (Some(author), Some(spelled)) = (element.author(), element.tie())
                        else {
                            continue;
                        };
                        let Who::Index(index) = author.who() else {
                            continue;
                        };
                        let held = if index == own {
                            Some(tie)
                        } else {
                            beside
                                .iter()
                                .find_map(|inc| tables.get(inc)?.get(&index).copied())
                                .or_else(|| known(index).flatten())
                        };
                        match held {
                            Some(held) if held != spelled || (index != own && held == tie) => {
                                return Ok(Some(Refused::Untied {
                                    index,
                                    spelled,
                                    held,
                                }));
                            }
                            None if known(index).is_some() => unnamed = true,
                            None if !unread.contains(&index) => unread.push(index),
                            _ => {}
                        }
                    }
                    if places && crowds(&beside, &tables, own, tie) {
                        return Ok(Some(Refused::Crowded));
                    }
                }
            }
            Ok(None)
        })?;
        Ok(match (refused, unnamed) {
            (Some(refused), _) => Checked::Refused(refused),
            (None, true) => Checked::Refused(Refused::Unnamed),
            (None, false) if unread.is_empty() => Checked::Passed,
            (None, false) => Checked::Unread(unread),
        })
    }

    /// docs/spec/fields/merge.yaml, Born; docs/spec/sync/peers.yaml, Indexed
    fn collided(
        &mut self,
        changes: &[Change<'_>],
        rows: &[Edited],
        own: u32,
        tie: Tie,
    ) -> Result<Checked, Stop> {
        let names = [own];
        let refused = self.each(changes, rows, &mut |fold, change| {
            let mut tables = Tables::new();
            for op in &change.edited.ops {
                for span in op.spans() {
                    let foreign = span.run.iter().any(|element| {
                        element.author().is_some_and(
                            |author| matches!(author.who(), Who::Index(index) if index != own),
                        ) && element.tie() == Some(tie)
                    });
                    if foreign
                        || (placing(op)
                            && crowds(&fold.beside(span, &names, &mut tables)?, &tables, own, tie))
                    {
                        return Ok(Some(Refused::Collided));
                    }
                }
            }
            Ok(None)
        })?;
        Ok(refused.map_or(Checked::Passed, Checked::Refused))
    }
}
