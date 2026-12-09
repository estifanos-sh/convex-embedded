//! docs/spec/sync/peers.yaml, Projected

use std::collections::{BTreeMap, BTreeSet};

use value::Value;

use crate::push::{Image, Push};
use crate::room::{Effect, Framed, Motion, Named};
use crate::types::Writes;

/// docs/spec/sync/peers.yaml, Ranked
pub type Record<'a> = (&'a Push, &'a Writes, &'a [Framed]);

impl Named {
    /// A record's room frame writes: what its run wrote, `written`, of rows `ours` answers are
    /// this room's, given the row's whole image in `push` where the record holds it, and nothing of
    /// another table or room (docs/spec/sync/peers.yaml, Effects). Each plain field it set resets
    /// its cell with its value and each it unset with none, an inserted row its row cell with its
    /// image, a deleted row its row cell, and a collaborative field's rows its field's cell, each
    /// carrying its field-log row; a held field's record carries its writer, its counter and its
    /// rows as `held` spells them, by `push.held`'s order (Ranked).
    pub fn project(
        (push, written, held): Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Self> {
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
        let inserted: BTreeSet<(&str, &str)> = push
            .inserts
            .iter()
            .map(|insert| (insert.table.as_str(), insert.local_id.as_str()))
            .collect();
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
                    ..
                } if ours(
                    table,
                    row_id,
                    whole.get(&(table.as_str(), row_id.as_str())).copied(),
                ) =>
                {
                    rows.insert((table, row_id));
                    if inserted.contains(&(table.as_str(), row_id.as_str())) {
                        let mut insert = Self::reset(table, row_id, "", false);
                        insert.value = Some(Value::Object(set.clone()));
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
                Image::Deleted { table, row_id } if ours(table, row_id, None) => {
                    writes.push(Self::reset(table, row_id, "", false));
                }
                Image::Value { .. } | Image::Deleted { .. } => {}
            }
        }
        for (table, row, field, sum, value) in Self::fielded(push, held) {
            if rows.contains(&(table.as_str(), row.as_str())) || ours(table, row, None) {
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
        writes
    }

    /// A record's collaborative writes, each its table, row and field, the sum a count's carries
    /// and what it writes: a field-log row its row's bytes, a held record its writer, counter and
    /// rows as `held` spells them (docs/spec/sync/peers.yaml, Ranked), none where its field no
    /// longer holds it.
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
        let records =
            push.held
                .iter()
                .zip(held.iter().map(Some).chain(std::iter::repeat(None)))
                .map(|(record, spelled)| {
                    let value = spelled.filter(|(_, _, rows)| !rows.is_empty()).map(
                        |(writer, index, rows)| {
                            let mut parts = vec![
                                Value::Bytes(writer.0.to_vec()),
                                Value::Int64(record.counter),
                                Value::Bytes(rows.clone()),
                            ];
                            parts.extend(index.map(|index| Value::Int64(i64::from(index))));
                            Value::Array(parts)
                        },
                    );
                    (&record.table, &record.row_id, &record.name, None, value)
                });
        logged.chain(records)
    }

    /// docs/spec/sync/peers.yaml, Ranked: a count's write crosses as the sum of its differences,
    /// which adds over whatever reset stands; any other collaborative write resets its cell.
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
