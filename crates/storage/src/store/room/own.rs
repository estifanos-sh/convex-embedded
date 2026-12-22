//! docs/spec/sync/peers.yaml, Projected

use std::collections::{BTreeMap, BTreeSet};

use value::Value;

use crate::StorageError;
use crate::push::{Image, Insert, Push};
use crate::room::{Effect, Framed, Motion, Named};
use crate::types::Writes;

/// docs/spec/sync/peers.yaml, Ranked
pub type Record<'a> = (&'a Push, &'a Writes, &'a [Framed]);

/// docs/spec/sync/peers.yaml, Projected
pub type Ours<'a> = dyn Fn(&str, &str, Option<&Value>) -> Result<bool, StorageError> + 'a;

impl Push {
    #[must_use]
    pub fn inserted(&self) -> rustc_hash::FxHashSet<(&str, &str)> {
        Insert::minted(&self.inserts)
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
        let whole: BTreeMap<(&str, &str), &Value> = push
            .after_images
            .iter()
            .filter_map(|image| match image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } => Some(((table.as_str(), row_id.as_str()), value)),
                Image::Deleted { .. } => None,
            })
            .collect();
        let mut writes = Vec::new();
        let mut rows: BTreeSet<(&str, &str)> = BTreeSet::new();
        let inserted = push.inserted();
        let mut unsets = written.unset.iter().peekable();
        for (at, image) in written.images.iter().enumerate() {
            let unset = unsets
                .next_if(|unset| usize::try_from(unset.image) == Ok(at))
                .map_or(&[][..], |unset| unset.fields.as_slice());
            match image {
                Image::Value {
                    table,
                    row_id,
                    value: Value::Object(set),
                    creation_time,
                    ..
                } => {
                    if !ours(
                        table,
                        row_id,
                        whole.get(&(table.as_str(), row_id.as_str())).copied(),
                    )? {
                        continue;
                    }
                    rows.insert((table, row_id));
                    if inserted.contains(&(table.as_str(), row_id.as_str())) {
                        // docs/spec/sync/peers.yaml, Placed
                        let mut image = set.clone();
                        image.insert("_creationTime", Value::Float64(*creation_time));
                        let mut insert = Self::reset(table, row_id, "", false);
                        insert.value = Some(Value::Object(image));
                        writes.push(insert);
                    }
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
                Image::Deleted { table, row_id } => {
                    if ours(table, row_id, None)? {
                        writes.push(Self::reset(table, row_id, "", false));
                    }
                }
                Image::Value { .. } => {}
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
                    epoch: None,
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

    /// docs/spec/sync/peers.yaml, Ranked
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
            epoch: None,
            motion: Motion::Stay,
            value: None,
        }
    }
}

/// docs/spec/sync/peers.yaml, Ranked, Superseded
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    pub room: String,
    pub header: Vec<u8>,
    pub signature: [u8; 64],
    pub claims: Vec<Claimed>,
    pub arrivals: Vec<(String, String)>,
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
