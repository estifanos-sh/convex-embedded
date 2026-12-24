//! docs/spec/sync/peers.yaml, Projected

use std::collections::BTreeSet;

use value::{Object, Value};

use crate::StorageError;
use crate::push::{Image, Insert, Push};
use crate::room::{Effect, Framed, Motion, Named};
use crate::types::{Patched, Writes};

/// docs/spec/sync/peers.yaml, Ranked
pub type Record<'a> = (&'a Push, &'a Writes, &'a [Framed]);

/// docs/spec/sync/peers.yaml, Projected
pub type Ours<'a> = dyn Fn(&str, &str, Option<&Value>) -> Result<bool, StorageError> + 'a;

impl Push {
    #[must_use]
    pub fn inserted(&self) -> rustc_hash::FxHashSet<(&str, &str)> {
        Insert::minted(&self.inserts)
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub fn wrote<'a>(
        &'a self,
        written: &'a Writes,
    ) -> impl Iterator<Item = (&'a Image, Wrote<'a>)> {
        let inserted = self.inserted();
        let patched = written.rows();
        self.after_images.iter().filter_map(move |image| {
            let wrote = match image {
                Image::Deleted { .. } => Wrote::Deleted,
                Image::Value { .. } if inserted.contains(&image.row()) => Wrote::Inserted,
                Image::Value { .. } => match patched.get(&image.row())? {
                    Patched {
                        set: Value::Object(set),
                        unset,
                        ..
                    } => Wrote::Patched { set, unset },
                    Patched { .. } => return None,
                },
            };
            Some((image, wrote))
        })
    }
}

/// docs/spec/sync/peers.yaml, Effects
#[derive(Clone, Copy, Debug)]
pub enum Wrote<'a> {
    Deleted,
    Inserted,
    Patched {
        set: &'a Object,
        unset: &'a [String],
    },
}

impl Image {
    /// docs/spec/sync/peers.yaml, Effects
    #[must_use]
    pub fn plain(&self) -> Object {
        let Self::Value {
            value: Value::Object(fields),
            collaborative,
            ..
        } = self
        else {
            return Object::new();
        };
        let mut plain = fields.clone();
        for field in collaborative {
            plain.remove(field);
        }
        plain
    }
}

impl Insert {
    #[must_use]
    pub fn minted(inserts: &[Self]) -> rustc_hash::FxHashSet<(&str, &str)> {
        inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect()
    }
}

impl Named {
    /// docs/spec/sync/peers.yaml, Projected, Effects
    pub fn project(
        (push, written, held): Record<'_>,
        ours: &Ours<'_>,
    ) -> Result<Vec<Self>, StorageError> {
        let mut writes = Vec::new();
        let mut rows: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (image, wrote) in push.wrote(written) {
            let (table, row_id) = image.row();
            let whole = match image {
                Image::Value { value, .. } => Some(value),
                Image::Deleted { .. } => None,
            };
            if !ours(table, row_id, whole)? {
                continue;
            }
            let plain;
            let (set, unset) = match (image, wrote) {
                (Image::Value { creation_time, .. }, Wrote::Inserted) => {
                    plain = image.plain();
                    // docs/spec/sync/peers.yaml, Placed
                    let mut placed = plain.clone();
                    placed.insert("_creationTime", Value::Float64(*creation_time));
                    let mut insert = Self::reset(table, row_id, "", false);
                    insert.value = Some(Value::Object(placed));
                    writes.push(insert);
                    (&plain, &[][..])
                }
                (_, Wrote::Patched { set, unset }) => (set, unset),
                (_, Wrote::Deleted | Wrote::Inserted) => {
                    writes.push(Self::reset(table, row_id, "", false));
                    continue;
                }
            };
            rows.insert((table, row_id));
            for (field, held) in set
                .iter()
                .map(|(field, held)| (field, Some(held)))
                .chain(unset.iter().map(|field| (field.as_str(), None)))
            {
                if field.starts_with('_') {
                    continue;
                }
                let mut reset = Self::reset(table, row_id, field, false);
                reset.value = held.cloned();
                writes.push(reset);
            }
        }
        for (table, row, field, sum, value) in Self::fielded(push, held) {
            if rows.contains(&(table.as_str(), row.as_str())) || ours(table, row, None)? {
                writes.push(Self {
                    table: table.clone(),
                    row: row.clone(),
                    field: field.clone(),
                    own: true,
                    effect: sum.map_or(Effect::Reset, Effect::Sum),
                    motion: Motion::Stay,
                    value,
                });
            }
        }
        Ok(writes)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    fn fielded<'a>(
        push: &'a Push,
        held: &'a [Framed],
    ) -> impl Iterator<
        Item = (
            &'a String,
            &'a String,
            &'a String,
            Option<i64>,
            Option<Value>,
        ),
    > + 'a {
        let logged = push.fields.iter().map(|field| {
            let sum = Self::sum(&field.row);
            let value = sum.is_none().then(|| Value::Bytes(field.row.clone()));
            (&field.table, &field.row_id, &field.field, sum, value)
        });
        let records = push
            .held
            .iter()
            .zip(held.iter().map(Some).chain(std::iter::repeat(None)))
            .map(|(record, spelled)| {
                let value = spelled.filter(|(_, _, rows, _)| !rows.is_empty()).map(
                    |(writer, index, rows, seed)| {
                        Value::Array(vec![
                            Value::Bytes(writer.0.to_vec()),
                            Value::Int64(record.counter),
                            Value::Bytes(rows.clone()),
                            index.map_or(Value::Null, |index| Value::Int64(i64::from(index))),
                            seed.map_or(Value::Null, |seed| {
                                Value::Bytes(seed.to_be_bytes().to_vec())
                            }),
                        ])
                    },
                );
                (&record.table, &record.row_id, &record.name, None, value)
            });
        logged.chain(records)
    }

    /// docs/spec/sync/peers.yaml, Floored
    fn sum(row: &[u8]) -> Option<i64> {
        let row = sequence::fold::Row::decode(row).ok()?;
        let mut sum: i64 = 0;
        for op in &row.ops {
            match op.form {
                sequence::fold::Form::Count { diff } if op.path.is_empty() => {
                    sum = sum.checked_add(diff)?;
                }
                _ => return None,
            }
        }
        (!row.ops.is_empty()).then_some(sum)
    }

    fn reset(table: &str, row: &str, field: &str, own: bool) -> Self {
        Self {
            table: table.to_owned(),
            row: row.to_owned(),
            field: field.to_owned(),
            own,
            effect: Effect::Reset,
            motion: Motion::Stay,
            value: None,
        }
    }
}

/// docs/spec/sync/peers.yaml, Headed, Superseded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    pub room: String,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub claims: Vec<Claimed>,
}

/// docs/spec/sync/peers.yaml, Superseded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claimed {
    pub writer: [u8; 17],
    /// docs/spec/fields/ids.yaml, Owner
    pub commit: [u8; 32],
    pub counter: u64,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub cells: Vec<(String, String, String)>,
}
