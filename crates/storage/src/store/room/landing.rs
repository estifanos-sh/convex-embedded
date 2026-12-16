//! docs/spec/sync/peers.yaml, Ranked, Departed

use std::collections::BTreeSet;

use sequence::room::{Author, Marks, Reference};
use value::Value;

use crate::room::{CellKey, Epoch, Motion, Order};
use crate::types::{Paired, RemoteIdMap};

/// docs/spec/sync/peers.yaml, Ranked
pub type Unit = (
    String,
    Marks,
    Vec<(String, Option<Reference>)>,
    Option<Epoch>,
);

impl Order<'_, '_> {
    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/sync/pages.yaml, Echo
    pub fn land(&mut self, rows: &[(&str, &str, &[Unit])]) -> Paired {
        let mut paired = Vec::new();
        for (table, row, units) in rows {
            let plain = units
                .iter()
                .find(|(unit, ..)| unit.is_empty())
                .and_then(|(.., epoch)| *epoch);
            for (unit, marks, cells, epoch) in *units {
                let epoch = plain.or(*epoch);
                paired.extend(self.landing((table, row, unit), cells, marks.clone(), epoch));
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

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First
    pub fn sourced(&mut self, reference: &Reference) -> Paired {
        let mut paired = Vec::new();
        for (table, row) in self.facts.sourced(&reference.digest) {
            if self
                .facts
                .landed(&table, &row, "")
                .is_some_and(|kept| kept.ts.is_some())
            {
                paired.extend(self.landing((&table, &row, ""), &[], Marks::default(), None));
            }
            self.facts.source(&reference.digest, (&table, &row), false);
        }
        self.filed(&paired)
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, Carried
    pub fn filed(&mut self, pairs: &[RemoteIdMap]) -> Paired {
        let rows = self.facts.paired(pairs);
        for pair in pairs {
            if let Some(unit) = self
                .facts
                .unit(&pair.table, &pair.local_document_id, None, false)
            {
                self.room.refiled(unit.table, &unit.row);
            }
        }
        rows
    }

    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/sync/pages.yaml, Echo
    fn landing(
        &mut self,
        (table, row, unit): (&str, &str, &str),
        cells: &[(String, Option<Reference>)],
        marks: Marks,
        epoch: Option<Epoch>,
    ) -> Vec<RemoteIdMap> {
        let kept = self.facts.landed(table, row, unit);
        let (ts, marks, cells, epoch) = match &kept {
            Some(kept) if kept.ts.is_some() => (
                kept.ts,
                kept.marks.clone(),
                kept.cells
                    .iter()
                    .map(|(name, source)| (name.clone(), source.map(|(reference, _)| reference)))
                    .collect::<Vec<_>>(),
                kept.epoch,
            ),
            _ => (None, marks, cells.to_vec(), epoch),
        };
        let own = !unit.is_empty();
        let cells: Vec<(String, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| {
                let source = source.map(|reference| {
                    let op = self
                        .facts
                        .cell((table, row, name), own, epoch, false)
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
                .filter(|(reference, _)| self.room.cells(reference).is_none())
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
            epoch,
        };
        if kept.as_ref() != Some(&landing) {
            self.facts.land((table, row, unit), landing.encode());
        }
        self.landed((table, row, unit), &landing);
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

    /// docs/spec/sync/peers.yaml, Departed
    fn landed(&mut self, (table, row, unit): (&str, &str, &str), landing: &UnitLanded) {
        let UnitLanded {
            marks,
            cells,
            epoch,
            ..
        } = landing;
        let own = !unit.is_empty();
        let epoch = if own {
            self.facts.epoch(table, row)
        } else {
            *epoch
        };
        let Some(number) = self.facts.unit(table, row, own.then_some(unit), true) else {
            return;
        };
        let landed: Vec<(CellKey, Option<(Reference, u32)>)> = cells
            .iter()
            .filter_map(|(name, source)| {
                Some((
                    self.facts.cell((table, row, name), own, epoch, true)?,
                    *source,
                ))
            })
            .collect();
        self.room.land(&number, &landed, marks.clone());
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/sync/peers.yaml, Released
    fn inserted(&self, reference: &Reference, (table, name): (&str, &str)) -> Option<String> {
        let (author, turn, cells) = self.room.cells(reference)?;
        let (unit, id) = cells.iter().find_map(|cell| {
            if cell.unit.field.is_some() {
                return None;
            }
            let (at, id, _) = self.facts.spell(&cell.unit)?;
            (at == table && self.facts.field(cell)? == name).then_some((cell.unit.clone(), id))
        })?;
        let placed = cells.iter().enumerate().any(|(op, cell)| {
            let Ok(op) = u32::try_from(op) else {
                return false;
            };
            cell.unit == unit
                && self.facts.field(cell).is_some_and(|field| field.is_empty())
                && self.room.motion(author, turn, op) == Motion::Stay
                && matches!(self.room.value(author, turn, op), Some(Value::Object(_)))
        });
        (placed && matches!(value::RowId::decode(&id), Some(value::RowId::Minted { .. })))
            .then_some(id)
    }
}

/// docs/spec/sync/peers.yaml, Ranked, Departed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitLanded {
    pub ts: Option<i64>,
    pub marks: Marks,
    pub cells: Vec<(String, Option<(Reference, u32)>)>,
    pub minted: Vec<String>,
    pub epoch: Option<Epoch>,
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
        out.option(self.epoch.as_ref(), &mut |out, epoch| {
            out.u32(epoch.author.account);
            out.u32(epoch.author.device);
            out.u32(epoch.turn);
            out.raw(&epoch.digest);
        });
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
        let epoch = input.option(&mut |input| {
            Ok(Epoch {
                author: Author {
                    account: input.u32()?,
                    device: input.u32()?,
                },
                turn: input.u32()?,
                digest: input.array()?,
            })
        })?;
        input.finish()?;
        Ok(Self {
            ts,
            marks,
            cells,
            minted,
            epoch,
        })
    }
}

/// docs/spec/sync/peers.yaml, Ranked
pub type LandedUnits = Vec<(String, String, Vec<(String, UnitLanded)>)>;
