//! docs/spec/sync/peers.yaml, Landed, Sourced, Snapshot

use std::collections::BTreeSet;

use sequence::room::{Marks, Reference};
use value::Value;

use super::frame::{Motion, Snapshots};
use super::key::{CellKey, UnitKey};
use crate::error::StorageError;
use crate::keyspace::names::Kind;
use crate::room::{Facts, Order, Rowed};
use crate::types::{Paired, RemoteIdMap};

/// docs/spec/sync/peers.yaml, Landed
pub type Unit = (String, Marks, Vec<(String, Option<Reference>)>);

impl Order<'_, '_> {
    /// docs/spec/sync/peers.yaml, Landed; docs/spec/queries.yaml, Together
    pub fn land(&mut self, rows: &[(&str, &str, &[Unit])]) -> Paired {
        let mut paired = Vec::new();
        for (table, row, units) in rows {
            let rowed = self.facts.rowed(table, row);
            for (unit, marks, cells) in *units {
                paired.extend(self.landing((table, row, unit), &rowed, cells, marks.clone()));
            }
        }
        self.filed(&paired)
    }

    /// docs/spec/sync/peers.yaml, Frame; docs/spec/sync/pages.yaml, Applied
    pub fn released(&mut self, table: &str, row: &str) {
        if let Some(unit) = self.facts.unit(table, row, None, false) {
            self.room.released(unit.table, &unit.row);
        }
    }

    /// docs/spec/queries.yaml, Together; docs/spec/storage/ids.md, First
    pub fn sourced(&mut self, reference: &Reference) -> Paired {
        let mut paired = Vec::new();
        for (table, row) in self.facts.sourced(&reference.digest) {
            if self
                .facts
                .landed(&table, &row, "")
                .is_some_and(|kept| kept.ts.is_some())
            {
                let rowed = self.facts.rowed(&table, &row);
                paired.extend(self.landing((&table, &row, ""), &rowed, &[], Marks::default()));
            }
            self.facts.source(&reference.digest, (&table, &row), false);
        }
        self.filed(&paired)
    }

    /// docs/spec/queries.yaml, Together; docs/spec/storage/ids.md, First
    fn filed(&mut self, pairs: &[RemoteIdMap]) -> Paired {
        self.facts.paired(pairs)
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/queries.yaml, Together
    fn landing(
        &mut self,
        (table, row, unit): (&str, &str, &str),
        rowed: &Rowed<'_>,
        cells: &[(String, Option<Reference>)],
        marks: Marks,
    ) -> Vec<RemoteIdMap> {
        let kept = self.facts.landed_in(table, rowed, unit);
        let (ts, marks, cells) = match &kept {
            Some(kept) if kept.ts.is_some() => (
                kept.ts,
                kept.marks.clone(),
                kept.cells
                    .iter()
                    .map(|(name, source)| (name.clone(), source.map(|(reference, _)| reference)))
                    .collect::<Vec<_>>(),
            ),
            _ => (None, marks, cells.to_vec()),
        };
        let own = !unit.is_empty();
        let cells: Vec<(String, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| {
                let source = source.map(|reference| {
                    let op = self
                        .facts
                        .cell_in((table, rowed, name), own, false)
                        .map_or_default(|cell| self.room.op(&reference, &cell));
                    (reference, op)
                });
                (name.clone(), source)
            })
            .collect();
        if !own {
            let unheld: BTreeSet<[u8; 32]> = cells
                .iter()
                .filter_map(|(_, source)| source.as_ref())
                .filter(|(reference, _)| self.room.cited_frame(&reference.digest).is_none())
                .map(|(reference, _)| reference.digest)
                .collect();
            for digest in &unheld {
                self.facts.source(digest, (table, row), true);
            }
        }
        let minted: BTreeSet<String> = if own {
            BTreeSet::new()
        } else {
            cells
                .iter()
                .filter_map(|(name, source)| {
                    let (reference, _) = source.as_ref()?;
                    self.inserted(reference, (table, name))
                })
                .filter(|minted| minted != row)
                .collect()
        };
        let landing = UnitLanded {
            ts,
            marks,
            cells,
            minted: minted.into_iter().collect(),
        };
        if kept.as_ref() != Some(&landing) {
            self.facts.land_in((table, rowed, unit), landing.encode());
        }
        self.landed((table, rowed, unit), &landing);
        landing
            .minted
            .iter()
            .map(|minted| RemoteIdMap {
                table: table.to_owned(),
                server_document_id: row.to_owned(),
                local_document_id: minted.clone(),
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Landed
    fn landed(&mut self, (table, row, unit): (&str, &Rowed<'_>, &str), landing: &UnitLanded) {
        let UnitLanded { marks, cells, .. } = landing;
        let own = !unit.is_empty();
        let Some(number) = self.facts.unit_in(table, row, own.then_some(unit), true) else {
            return;
        };
        let landed: Vec<(CellKey, Option<(Reference, u32)>)> = cells
            .iter()
            .filter_map(|(name, source)| {
                Some((self.facts.cell_in((table, row, name), own, true)?, *source))
            })
            .collect();
        self.room.land(&number, &landed, marks.clone());
    }

    /// docs/spec/queries.yaml, Together; docs/spec/sync/peers.yaml, Overlaid
    fn inserted(&self, reference: &Reference, (table, name): (&str, &str)) -> Option<String> {
        let (frame, held) = self.room.cited_frame(&reference.digest)?;
        let table = self.facts.ordinal(Kind::Table, table, false)?;
        let name = self.facts.ordinal(Kind::Field, name, false)?;
        let unit = held.writes.iter().find_map(|write| {
            let unit = &write.cell.unit;
            (unit.field.is_none() && unit.table == table && write.cell.field == name)
                .then_some(unit)
        })?;
        let (_, id, _) = self.facts.spell(unit)?;
        let row = self.facts.ordinal(Kind::Field, "", false)?;
        let placed = held.positions(unit).any(|at| {
            let Ok(op) = u32::try_from(at) else {
                return false;
            };
            held.writes
                .get(at)
                .is_some_and(|write| write.cell.field == row)
                && self.room.motion(frame.author, frame.turn, op) == Motion::Stay
                && matches!(
                    self.room.value(frame.author, frame.turn, op),
                    Some(Value::Object(_))
                )
        });
        (placed && matches!(value::RowId::decode(&id), Some(value::RowId::Minted { .. })))
            .then_some(id)
    }
}

/// docs/spec/sync/peers.yaml, Landed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitLanded {
    pub ts: Option<i64>,
    pub marks: Marks,
    pub cells: Vec<(String, Option<(Reference, u32)>)>,
    pub minted: Vec<String>,
}

impl UnitLanded {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        out.option(self.ts.as_ref(), &mut |out, ts| out.i64(*ts));
        self.marks.encode(&mut out);
        out.list(&self.cells, &mut |out, (name, source)| {
            out.str(name);
            out.option(source.as_ref(), &mut |out, (reference, op)| {
                reference.encode(out);
                out.u32(*op);
            });
        });
        out.list(&self.minted, &mut |out, minted| out.str(minted));
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut input = value::Reader::new(bytes);
        let ts = input.option(&mut value::Reader::i64)?;
        let marks = Marks::read(&mut input)?;
        let cells = input.list(&mut |input| {
            Ok((
                input.str()?,
                input.option(&mut |input| Ok((Reference::read(input)?, input.u32()?)))?,
            ))
        })?;
        let minted = input.list(&mut value::Reader::str)?;
        input.finish()?;
        Ok(Self {
            ts,
            marks,
            cells,
            minted,
        })
    }
}

/// docs/spec/sync/peers.yaml, Landed
pub type LandedUnits = Vec<(String, String, Vec<(String, UnitLanded)>)>;

impl Facts<'_, '_> {
    /// docs/spec/sync/peers.yaml, Landed
    #[must_use]
    pub fn landed(&self, table: &str, row: &str, unit: &str) -> Option<UnitLanded> {
        self.unit_landed(&self.landing(table, row, unit)?)
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/storage/ids.md, First
    #[must_use]
    pub(super) fn landed_in(&self, table: &str, row: &Rowed<'_>, unit: &str) -> Option<UnitLanded> {
        self.unit_landed(&self.landing_in(table, row, unit)?)
    }

    fn unit_landed(&self, entry: &[u8]) -> Option<UnitLanded> {
        match UnitLanded::decode(entry) {
            Ok(landed) => Some(landed),
            Err(refusal) => {
                self.fail(StorageError::unread("a kept room landing", &refusal));
                None
            }
        }
    }
}

impl Snapshots for &Facts<'_, '_> {
    /// docs/spec/fields/ids.yaml, Prefix
    fn rowed(&mut self, cell: &CellKey) -> bool {
        cell.unit.field.is_none() && self.field(cell).is_some_and(|field| field.is_empty())
    }

    fn marks(&mut self, unit: &UnitKey) -> Option<Marks> {
        let (table, row, field) = self.spell(unit)?;
        Some(
            self.landed(&table, &row, field.as_deref().unwrap_or_default())?
                .marks,
        )
    }

    /// docs/spec/sync/peers.yaml, Sourced
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)> {
        let (table, row, field) = self.spell(&cell.unit)?;
        let landing = self.landed(&table, &row, field.as_deref().unwrap_or_default())?;
        let name = self.field(cell)?;
        landing
            .cells
            .iter()
            .find(|(at, _)| *at == name)
            .and_then(|(_, source)| *source)
    }
}
