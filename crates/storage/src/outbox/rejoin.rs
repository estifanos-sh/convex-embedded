//! docs/spec/storage/outbox.md, Left

use super::Behind;
use super::Other;
use super::Outbox;
use super::aborted;
use super::base::Based;
use super::base::unbased;
use super::file::Place;
use super::file::Seal;
use super::file::Writer;
use super::index::Call;
use super::index::Index;
use super::index::Rows;
use super::io;
use super::record::BASED;
use super::record::CODED;
use super::record::Plain;
use super::record::Row;
use super::rename::renamed;
use crate::error::StorageError;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;
use std::borrow::Cow;
use std::sync::Arc;
use value::Object;
use value::Value;

/// docs/spec/storage/outbox.md, Left
pub(super) struct Rejoin {
    pub(super) file: usize,
    pub(super) form: Seal,
    pub(super) index: Index,
    pub(super) known: FxHashSet<String>,
}

impl Outbox {
    pub(crate) const fn rejoining(&self) -> bool {
        matches!(
            self.other,
            Other::Left {
                rejoin: Some(_),
                ..
            }
        )
    }

    /// docs/spec/storage/outbox.md, Left
    pub fn rejoin(&mut self) -> Result<(), StorageError> {
        let Other::Left { rejoin, .. } = &mut self.other else {
            return Ok(());
        };
        let Some(rejoin) = rejoin.take() else {
            return Ok(());
        };
        self.rejoined(&rejoin).map_err(aborted)
    }

    fn rejoined(&mut self, rejoin: &Rejoin) -> Result<(), StorageError> {
        self.opened()?;
        let source = (Arc::clone(&self.files[rejoin.file]), rejoin.form.clone());
        let file = Arc::clone(&self.files[self.current]);
        let mut writer = Writer::new(
            file.as_ref(),
            self.end,
            self.sealing(Place::Calls(self.epoch)),
        );
        let mut index = std::mem::take(&mut self.index);
        let laid = Self::rejoining_lay(&mut index, rejoin, &source, &mut writer)
            .and_then(|()| writer.flush());
        self.index = index;
        if let Err(error) = laid {
            return Err(self.withdraw(writer.end(), error));
        }
        self.end = writer.end();
        self.held = self.held.max(self.end);
        self.durability = self.durability.laid(self.epoch);
        self.sync()?;
        let left = self.files[rejoin.file].as_ref();
        left.truncate(0).and_then(|()| left.sync()).map_err(io)?;
        self.behind = Behind::Gone;
        self.mark(false)
    }

    fn rejoining_lay(
        index: &mut Index,
        rejoin: &Rejoin,
        source: &(Arc<dyn lsm::File>, Seal),
        writer: &mut Writer<'_>,
    ) -> Result<(), StorageError> {
        for (identity, renamed) in &rejoin.index.renamed {
            let pairs: Vec<(String, String)> = renamed
                .iter()
                .filter(|from| !index.bound(identity).contains_key(*from))
                .filter_map(|from| {
                    rejoin
                        .index
                        .bound(identity)
                        .get(from)
                        .map(|to| (from.clone(), to.clone()))
                })
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let frame = Plain::Bound {
                identity: Cow::Borrowed(identity),
                pairs: Cow::Owned(pairs),
            };
            let spot = writer.written(&frame)?;
            index.take(frame, spot);
        }
        let Some(left) = rejoin.index.rows.rows() else {
            return Ok(());
        };
        let mut newest: FxHashMap<Row, usize> = FxHashMap::default();
        for call in left.calls.iter().flatten() {
            let named = index
                .rows
                .rows()
                .is_some_and(|rows| rows.at.contains_key(&call.id));
            if named || rejoin.known.contains(&call.id) {
                continue;
            }
            // docs/spec/storage/outbox.md, Left
            let held = |base: &usize| {
                left.stood.get(*base).is_some_and(|stood| {
                    index
                        .rows
                        .rows()
                        .is_some_and(|rows| rows.keys.contains_key(&stood.row))
                })
            };
            let body = if call.stands.iter().flatten().any(held) {
                let mut called = Self::called(source, call)?;
                called.whole(&mut |nth| Self::stood_whole(source, left, call, nth))?;
                called.rename(index.bound(&call.identity));
                called.body()
            } else {
                for &base in call.stands.iter().flatten() {
                    if left
                        .stood
                        .get(base)
                        .is_none_or(|stood| newest.get(&stood.row) == Some(&base))
                    {
                        continue;
                    }
                    let (row, body) = Self::based_body(source, left, base, &index.bound)?;
                    let spot = writer.record(BASED, &body)?;
                    newest.insert(row.clone(), base);
                    index.take_based(row, spot);
                }
                Self::call_body(source, index.bound(&call.identity), call)?
            };
            let spot = writer.record(CODED, &body)?;
            index.take_coded(&call.id, &call.identity, &body, spot)?;
            if call.cut {
                let frame = Plain::Cut(Cow::Borrowed(&call.id));
                let spot = writer.written(&frame)?;
                index.take(frame, spot);
            }
        }
        // docs/spec/storage/outbox.md, Base
        for (base, stood) in left.stood.iter().enumerate() {
            if stood.newest && newest.get(&stood.row).is_some_and(|&laid| laid != base) {
                let (row, body) = Self::based_body(source, left, base, &index.bound)?;
                let spot = writer.record(BASED, &body)?;
                index.take_based(row, spot);
            }
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Base
    pub(super) fn based_body(
        source: &(Arc<dyn lsm::File>, Seal),
        rows: &Rows,
        base: usize,
        bound: &FxHashMap<String, FxHashMap<String, String>>,
    ) -> Result<(Row, Vec<u8>), StorageError> {
        let stood = rows.stood.get(base).ok_or_else(unbased)?;
        let mut body = Self::read_at(source, stood.spot)?;
        let bound = bound.get(&stood.row.0);
        let unnamed = Based::head(&body)?.0.is_none();
        if unnamed || bound.is_some() {
            let mut based = Based::decode(&body, &stood.row.0)?;
            if bound.is_some_and(|bound| renamed(&mut based.value, bound)) || unnamed {
                body = based.body();
            }
        }
        Ok((stood.row.clone(), body))
    }

    /// docs/spec/storage/outbox.md, Base
    pub(super) fn stood_whole(
        source: &(Arc<dyn lsm::File>, Seal),
        rows: &Rows,
        call: &Call,
        nth: usize,
    ) -> Result<Option<Object>, StorageError> {
        let Some(stood) = call
            .stands
            .get(nth)
            .copied()
            .flatten()
            .and_then(|base| rows.stood.get(base))
        else {
            return Ok(None);
        };
        match Based::decode(&Self::read_at(source, stood.spot)?, &stood.row.0)?.value {
            Value::Object(fields) => Ok(Some(fields)),
            _ => Err(unbased()),
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) const fn next(&self) -> u64 {
        if self.epoch > self.floor {
            self.epoch + 1
        } else {
            self.floor + 1
        }
    }
}
