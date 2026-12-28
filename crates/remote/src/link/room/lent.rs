//! docs/spec/sync/peers.yaml, Room, Lent; docs/spec/storage/durability.md, Marker, Savepoint

use std::collections::BTreeSet;
use std::sync::Arc;

use storage::StorageError;
use storage::room::{Event, Frame, Keep, Order, Pruned, Room};

use super::draft::Draft;
use super::message::{Message, header_bytes, undecoded};
use super::types::Principal;
use super::verdicts::Rejection;
use super::{Author, Carried, Moved, Stream, Unit};

impl Stream {
    #[must_use]
    pub fn reading(&self) -> Draft<'_> {
        Draft::new(self, &self.members, &self.withheld)
    }

    pub(super) fn lend<T>(
        &mut self,
        work: impl FnOnce(&mut Draft<'_>, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.lend_by(None, work)
    }

    fn lend_by<T>(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
        work: impl FnOnce(&mut Draft<'_>, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.stepped(covers, |event, draft| draft.lend_in(event, work))
    }

    fn stepped<T>(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
        work: impl FnOnce(&Event<'_, '_>, &mut Draft<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let store = Arc::clone(&self.store);
        let mut draft = self.reading();
        draft.covers = covers;
        let done = store.rooms().event(|event| work(event, &mut draft))?;
        let delta = draft.finish();
        self.publish(delta);
        Ok(done)
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn restore(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(u64, Moved), StorageError> {
        self.stepped(covers, |event, draft| draft.seated(event))
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    pub fn order<T>(
        &mut self,
        covers: Option<&dyn storage::room::Covers>,
        work: impl FnOnce(&mut Room, &mut dyn storage::room::Snapshots) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.lend_by(covers, |_, order| work(order.room, &mut &order.facts))
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    pub fn room<T>(&self, read: impl FnOnce(&Room) -> T) -> Option<T> {
        self.store.rooms().view(self.order, read)
    }

    /// docs/spec/sync/peers.yaml, Seat; docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub fn me(&self) -> Option<Author> {
        self.store.rooms().me(self.order)
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub fn carried(&self, principal: Principal) -> Result<Option<Carried>, StorageError> {
        self.store.rooms().event(|event| {
            event.order((self.order, &self.name), |order| {
                let (header, signature) =
                    order.room.principal(&principal.writer, principal.counter)?;
                Some((header_bytes(header), *signature))
            })
        })
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room, Forked, Lent; docs/spec/storage/durability.md, Marker, Savepoint
    pub fn lend_in<T>(
        &mut self,
        event: &Event<'_, '_>,
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        self.lend_as(event, (false, &BTreeSet::new()), work)
    }

    /// docs/spec/sync/peers.yaml, Lent
    pub(super) fn read_in<T>(
        &mut self,
        event: &Event<'_, '_>,
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        let mut moved = Moved::default();
        if !event.seated(self.stream.order) {
            moved = self.seated(event)?.1;
        }
        let done = event.order((self.stream.order, &self.stream.name), work)?;
        Ok((done, moved))
    }

    /// docs/spec/sync/peers.yaml, Lent
    fn lend_as<T>(
        &mut self,
        event: &Event<'_, '_>,
        (closing, again): (bool, &BTreeSet<(String, String)>),
        work: impl FnOnce(&mut Self, &mut Order<'_, '_>) -> T,
    ) -> Result<(T, Moved), StorageError> {
        let stream = self.stream;
        let mut moved = Moved::default();
        if !event.seated(stream.order) {
            moved = self.seated(event)?.1;
        }
        let (done, shown) = event.order((stream.order, &stream.name), |order| {
            let done = work(self, order);
            self.prune(order);
            let mut shown = self.show_in(event, order, closing, again);
            let renamed = std::mem::take(&mut self.renamed);
            shown.rows.extend(renamed.rows);
            shown.paired.extend(renamed.hosted);
            let keep = self.kept_in(order);
            order.facts.keep(&keep, order.room.me());
            (done, shown)
        })?;
        moved.join(shown);
        Ok((done, moved))
    }

    /// docs/spec/sync/peers.yaml, Switched, Departed
    fn show_in(
        &mut self,
        event: &Event<'_, '_>,
        order: &mut Order<'_, '_>,
        closing: bool,
        again: &BTreeSet<(String, String)>,
    ) -> Moved {
        if again.is_empty() && !order.room.owes() {
            return Moved::default();
        }
        let stream = self.stream;
        let resolve = |table: &str, id: value::RowId<'_>| Ok(event.resolve(table, id)?.filed());
        let renders = order.renders(
            (&stream.tables, again),
            &|table, id, switched| match self.covers {
                _ if closing => Ok(true),
                Some(covers) => event.switched((table, id), &stream.name, switched, covers),
                None => Ok(switched == storage::room::Switched::Marked),
            },
            &|table, id, value| Ok(closing || (stream.rule)(&resolve, table, id, value)?),
            (&mut |_| {}, &mut 0),
        );
        let renders = match renders {
            Ok(renders) => renders,
            Err(error) => {
                order.facts.fail(error);
                return Moved::default();
            }
        };
        let Some((rows, rendered)) = order.facts.render(&renders) else {
            return Moved::default();
        };
        for render in renders.iter().filter(|render| {
            rendered
                .unlanded
                .iter()
                .any(|(table, id)| *table == render.table && *id == render.id)
        }) {
            order.unshowing(&render.table, &render.row);
        }
        Moved {
            rows,
            placed: rendered.placed,
            left: rendered.left,
            changed: rendered.changed,
            ..Moved::default()
        }
    }

    /// docs/spec/storage/durability.md, Marker
    pub(super) fn keep(&mut self, frame: &Frame) {
        self.kept.insert((frame.header.author, frame.header.turn));
    }

    /// docs/spec/sync/peers.yaml, Forked
    fn prune(&mut self, order: &mut Order<'_, '_>) {
        for (author, turn, left) in order.room.prune(&mut |_, _| {}) {
            self.kept.insert((author, turn));
            if left == Pruned::Gone {
                self.retire(order, (author, turn));
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Forked, Committed; docs/spec/storage/durability.md, Marker
    fn kept_in(&mut self, order: &mut Order<'_, '_>) -> Keep {
        self.prune(order);
        let frames = std::mem::take(&mut self.kept)
            .into_iter()
            .map(|key| order.kept(key, self.rejection(order, key)))
            .collect();
        Keep {
            frames,
            facts: Vec::new(),
        }
    }

    /// docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Room
    fn seated(&mut self, event: &Event<'_, '_>) -> Result<(u64, Moved), StorageError> {
        let stream = self.stream;
        let stored = event.stored(&stream.name)?;
        let queued = event.pushes(&stream.name)?;
        self.kept.clear();
        self.delta.told.clear();
        let seated = event.seated(stream.order);
        let work = |order: &mut Order<'_, '_>| {
            order.room.claims_mut().clear();
            let mut deletions = Vec::new();
            let restored = order.restore(&stored, &mut |entry| {
                let Ok(Message::Delete { deletion }) = Message::decode(entry, &stream.name) else {
                    return Err(undecoded());
                };
                deletions.push(deletion);
                Ok(())
            });
            let (proofs, verdicts) = match restored {
                Ok(restored) => restored,
                Err(error) => {
                    order.facts.fail(error);
                    return Moved::default();
                }
            };
            for deletion in &deletions {
                self.rehold(order, deletion);
            }
            for author in proofs {
                order.facts.keep(
                    &Keep {
                        frames: Vec::new(),
                        facts: vec![order.proof_kept(author)],
                    },
                    order.room.me(),
                );
            }
            let keys: Vec<(Author, u32)> = verdicts.iter().map(|(key, _)| *key).collect();
            for (key, units) in verdicts {
                self.delta.told.insert(key, Rejection::new(units));
            }
            // docs/spec/sync/peers.yaml, Committed
            for key in keys {
                self.retire(order, key);
            }
            order.reclaimed(&queued);
            self.depart(order);
            self.unsigned(order);
            self.prune(order);
            let shown = self.show_in(event, order, false, &BTreeSet::new());
            let keep = self.kept_in(order);
            order.facts.keep(&keep, order.room.me());
            shown
        };
        let moved = if seated {
            event.order((stream.order, &stream.name), work)?
        } else {
            event.reseat((stream.order, &stream.name), work)?
        };
        Ok((u64::try_from(stored.records()).unwrap_or(u64::MAX), moved))
    }

    /// docs/spec/sync/peers.yaml, Room, Forked
    pub(super) fn depart(&self, order: &mut Order<'_, '_>) {
        for author in self.members.vacated() {
            order.room.remove(storage::room::Departed::Device(*author));
        }
    }

    /// docs/spec/sync/peers.yaml, Committed
    pub fn again_in(
        &mut self,
        event: &Event<'_, '_>,
        rows: &BTreeSet<(String, String)>,
    ) -> Result<Moved, StorageError> {
        Ok(self.lend_as(event, (false, rows), |_, _| ())?.1)
    }

    /// docs/spec/sync/peers.yaml, Walked
    pub fn holds_in(
        &mut self,
        event: &Event<'_, '_>,
        table: &str,
        row: &str,
    ) -> Result<(bool, Moved), StorageError> {
        self.lend_in(event, |draft, order| {
            order.holding(&draft.stream.tables, table, row)
        })
    }

    /// docs/spec/sync/peers.yaml, Frame; docs/spec/sync/pages.yaml, Applied
    pub fn released_in(
        &mut self,
        event: &Event<'_, '_>,
        table: &str,
        row: &str,
    ) -> Result<Moved, StorageError> {
        Ok(self
            .lend_in(event, |_, order| order.released(table, row))?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Room, Overlaid
    pub fn unseat_in(&mut self, event: &Event<'_, '_>) -> Result<Moved, StorageError> {
        let (met, mut moved) = self.lend_in(event, |_, order| order.met())?;
        moved.join(self.lend_as(event, (true, &met), |_, _| ())?.1);
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/sync/pages.yaml, Echo
    pub fn land_in(
        &mut self,
        event: &Event<'_, '_>,
        rows: &[(&str, &str, &[Unit])],
    ) -> Result<Moved, StorageError> {
        if rows.is_empty() {
            return Ok(Moved::default());
        }
        let (named, mut moved) = self.lend_in(event, |_, order| order.land(rows))?;
        moved.rows.extend(named.rows);
        moved.paired.extend(named.hosted);
        Ok(moved)
    }
}
