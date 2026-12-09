//! The projection of one commit into each room it writes, by its cells' names.

use storage::room::{Event, Order};

use super::types::{Motion, Named};
use super::{BTreeMap, BTreeSet, Effect, Image, Push, Stream, Value, Writes};

/// Whether a row, given its image, is the room's at a place of [`frames`]' streams.
pub type Ours<'a> = dyn Fn(usize, &str, &str, Option<&Value>) -> bool + 'a;

/// A record as its room frames project it: its push, what its run wrote, and each of its held
/// records' writer and rows as a room frame spells them, by `push.held`'s order
/// (docs/spec/sync/peers.yaml, Ranked).
pub type Record<'a> = (&'a Push, &'a Writes, &'a [storage::room::Framed]);

/// What frames a room's writes at a place of [`frames`]' streams, given its stream and its order
/// lent in the commit's transaction, answering the frame's digest, none where that stream writes
/// no frame (docs/spec/sync/peers.yaml, Forked).
pub type Framer<'a> =
    dyn FnMut(usize, &mut Stream, &mut Order<'_, '_>, &[Named]) -> Option<[u8; 32]> + 'a;

/// docs/spec/sync/peers.yaml, Released: one row's render, by its table and the id its frames name
/// it by, and what each of its plain cells shows, by field.
pub type Rendered = (String, String, Vec<(String, storage::room::Shown)>);

/// docs/spec/sync/peers.yaml, Projected, Departed: the commit of `push`, whose run wrote `written`,
/// projected into the room of each of `streams` inside that commit's transaction, `event`, each
/// room's order lent to it once a pass: `ours` answering whether a row, given its whole image, is
/// the room's at that place, framed by `frame` (given the room's place, its stream, its order and
/// its writes, it answers the frame's digest). A room the record moves a row out of frames first,
/// its departures and the rest of its projection in its one frame, so the arrival of that row
/// elsewhere names that frame's digest; a room the record writes nothing of frames nothing.
///
/// # Errors
/// A room's event that failed in the commit's transaction, which fails the commit: a room whose
/// order an earlier event dropped is seated again from its records first, so only the store's
/// failure, or a record of it that does not decode, fails a commit.
pub fn frames(
    event: &Event<'_, '_>,
    streams: &mut [&mut Stream],
    (push, written, held): Record<'_>,
    ours: &Ours<'_>,
    frame: &mut Framer<'_>,
) -> Result<(), storage::StorageError> {
    let mut departed: BTreeMap<(String, String), [u8; 32]> = BTreeMap::new();
    let mut framed: BTreeSet<usize> = BTreeSet::new();
    for leaving in [true, false] {
        for (at, stream) in streams.iter_mut().enumerate() {
            if framed.contains(&at) {
                continue;
            }
            let ours = |table: &str, row: &str, value: Option<&Value>| ours(at, table, row, value);
            let moved = stream.lend_in(event, |stream, order| {
                let mut named = stream.departing_rows(order, push, &ours);
                if leaving == named.is_empty() {
                    return None;
                }
                let left: Vec<(String, String)> = named
                    .iter()
                    .map(|departure| (departure.table.clone(), departure.row.clone()))
                    .collect();
                named.extend(stream.projected(order, (push, written, held), &ours));
                if named.is_empty() {
                    return Some(None);
                }
                stream.arriving(order, &departed, &mut named);
                Some(frame(at, stream, order, &named).map(|digest| (left, digest)))
            })?;
            let Some(moved) = moved else {
                continue;
            };
            framed.insert(at);
            if let Some((left, digest)) = moved {
                for row in left {
                    departed.insert(row, digest);
                }
            }
        }
    }
    Ok(())
}

/// docs/spec/sync/peers.yaml, Projected: a record's writes by their cells' names, each end
/// numbering the cells its own way.
pub(super) struct Projection;

impl Projection {
    /// A record's room frame writes: what its run wrote, `written`, of rows `ours` answers are
    /// this room's, given the row's whole image in `push` where the record holds it, and nothing of
    /// another table or room (docs/spec/sync/peers.yaml, Effects). Each plain field it set resets
    /// its cell with its value and each it unset with none, an inserted row its row cell with its
    /// image, a deleted row its row cell, and a collaborative field's rows its field's cell, each
    /// carrying its field-log row; a held field's record carries its writer, its counter and its
    /// rows as `held` spells them, by `push.held`'s order (Ranked).
    pub(super) fn project(
        (push, written, held): Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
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
                writes.push(Named {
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
    pub(super) fn fielded<'a>(
        push: &'a Push,
        held: &'a [storage::room::Framed],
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
    pub(super) fn sum(row: &[u8]) -> Option<i64> {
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

    pub(super) fn reset(table: &str, row: &str, field: &str, own: bool) -> Named {
        Named {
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
