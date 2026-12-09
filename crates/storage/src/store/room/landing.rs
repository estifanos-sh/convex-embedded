//! docs/spec/sync/peers.yaml, Ranked, Departed

use std::collections::BTreeSet;

use sequence::room::{Marks, Reference};
use value::Value;

use crate::room::{CellKey, Epoch, Motion, Order, UnitKey, UnitLanded};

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

    /// The page commit that carried the answer kept its landing on the row (stamped with the
    /// snapshot it was read at), the newest of the row's answers: where the store keeps a stamped
    /// one, it is what lands; one kept unstamped is replaced by this answer's.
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
        // Each unit of a minted row the marks decide keeps them too: once its writes go, a frame
        // writing that row by its minted id reads them under its own name.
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

    /// `landing` landed in the room order: its marks decide the frames they name at its unit, in
    /// every epoch of its row, and at every unit of the rows it minted, and its sources set the
    /// floors of its cells in the epoch it states, the row's plain unit's for a collaborative
    /// field (docs/spec/sync/peers.yaml, Departed).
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

    /// The rows of `table` the frame `reference` names inserted, by the id its author minted, where
    /// this end holds that frame.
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
