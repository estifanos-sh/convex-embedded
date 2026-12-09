//! docs/spec/sync/peers.yaml, Ranked, Departed

use std::collections::BTreeSet;

use sequence::room::{Author, Marks, Reference};
use value::Value;

use crate::room::{CellKey, Epoch, Motion, Order, UnitKey};

/// docs/spec/sync/peers.yaml, Ranked
pub type Unit = (
    String,
    Marks,
    Vec<(String, Option<Reference>)>,
    Option<Epoch>,
);

impl Order<'_, '_> {
    pub fn land(&mut self, rows: &[(&str, &str, &[Unit])]) {
        for (table, row, units) in rows {
            let plain = units
                .iter()
                .find(|(unit, ..)| unit.is_empty())
                .and_then(|(.., epoch)| *epoch);
            for (unit, marks, cells, epoch) in *units {
                let epoch = plain.or(*epoch);
                self.landing((table, row, unit), cells, marks.clone(), epoch);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked
    fn landing(
        &mut self,
        (table, row, unit): (&str, &str, &str),
        cells: &[(String, Option<Reference>)],
        marks: Marks,
        epoch: Option<Epoch>,
    ) {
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
        let minted: BTreeSet<String> = if own {
            BTreeSet::new()
        } else {
            cells
                .iter()
                .filter_map(|(_, source)| source.as_ref())
                .flat_map(|(reference, _)| self.inserted(reference, table))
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
        for minted in &landing.minted {
            let Some(at) = self.facts.unit(table, minted, None, false) else {
                continue;
            };
            let units: BTreeSet<Option<u32>> = self
                .room
                .row_cells(at.table, &at.row)
                .map(|cell| cell.unit.field)
                .collect();
            for field in units {
                let unit = match field {
                    Some(field) => {
                        let Some(name) = self.facts.field(&CellKey {
                            unit: at.clone(),
                            field,
                            epoch: None,
                        }) else {
                            continue;
                        };
                        name
                    }
                    None => String::new(),
                };
                let decided = UnitLanded {
                    ts: None,
                    marks: landing.marks.clone(),
                    cells: Vec::new(),
                    minted: Vec::new(),
                    epoch: if unit.is_empty() { epoch } else { None },
                };
                self.facts.land((table, minted, &unit), decided.encode());
            }
        }
        self.landed((table, row, unit), &landing);
    }

    /// docs/spec/sync/peers.yaml, Departed
    fn landed(&mut self, (table, row, unit): (&str, &str, &str), landing: &UnitLanded) {
        let UnitLanded {
            marks,
            cells,
            minted,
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
        for minted in minted {
            let Some(at) = self.facts.unit(table, minted, None, false) else {
                continue;
            };
            let units: BTreeSet<UnitKey> = self
                .room
                .row_cells(at.table, &at.row)
                .map(|cell| cell.unit.clone())
                .collect();
            for unit in units {
                self.room.land(&unit, &[], marks.clone());
            }
        }
        self.room.land(&number, &landed, marks.clone());
    }

    /// docs/spec/sync/peers.yaml, Released
    fn inserted(&self, reference: &Reference, table: &str) -> Vec<String> {
        let Some((author, turn, cells)) = self.room.cells(reference) else {
            return Vec::new();
        };
        cells
            .iter()
            .enumerate()
            .filter_map(|(op, cell)| {
                let op = u32::try_from(op).ok()?;
                let stays = self.room.motion(author, turn, op) == Motion::Stay;
                let image = self.room.value(author, turn, op);
                if cell.unit.field.is_some() || !stays || !matches!(image, Some(Value::Object(_))) {
                    return None;
                }
                let (at, id, _) = self.facts.spell(&cell.unit)?;
                let field = self.facts.field(cell)?;
                (at == table && field.is_empty()).then_some(id)
            })
            .collect()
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

    /// # Errors
    /// Bytes that are not [`Self::encode`]'s.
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

/// docs/spec/sync/peers.yaml, Ranked: the room rows an answer carried, each by its table and
/// hosted id, with its fold units' landings by name (empty for the plain fields).
pub type LandedUnits = Vec<(String, String, Vec<(String, UnitLanded)>)>;
