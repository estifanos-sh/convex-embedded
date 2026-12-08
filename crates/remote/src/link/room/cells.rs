//! A room's cells and the projection of one commit into each room it writes.

use super::types::{Epoch, Motion, Named};
use super::{BTreeMap, BTreeSet, Effect, Image, Push, Stream, Value, Write, Writes};

/// Whether a row, given its image, is the room's at a place of [`frames`]' streams.
pub type Ours<'a> = dyn Fn(usize, &str, &str, Option<&Value>) -> bool + 'a;

/// A record as its room frames project it: its push, what its run wrote, and each of its held
/// records' writer and rows as a room frame spells them, by `push.held`'s order
/// (docs/spec/sync/peers.yaml, Ranked).
pub type Record<'a> = (&'a Push, &'a Writes, &'a [storage::room::Framed]);

/// What frames a room's writes at a place of [`frames`]' streams, answering the frame's digest,
/// none where that stream writes no frame (docs/spec/sync/peers.yaml, Forked).
pub type Framer<'a> = dyn FnMut(usize, &mut Stream, &[Named]) -> Option<[u8; 32]> + 'a;

/// docs/spec/sync/peers.yaml, Released: one row's render, by its table and the id its frames name
/// it by, and what each of its plain cells shows, by field.
pub type Rendered = (String, String, Vec<(String, storage::room::Shown)>);

/// A cell by its name: its table, row and field, and the row's epoch it is a cell of.
pub(super) type Name = (String, String, String, Option<Epoch>);

/// A fold unit by its name: its table and row, the collaborative field it is the cell of (none for
/// the row's plain fields), and the row's epoch.
pub(super) type UnitName = (String, String, Option<String>, Option<Epoch>);

/// docs/spec/sync/peers.yaml, Projected, Departed: the commit of `push`, whose run wrote `written`,
/// projected into the room of each of `streams`, `ours` answering whether a row, given its whole
/// image, is the room's at that place,
/// framed by `frame` (given the room's place, its stream and its writes, it answers the frame's
/// digest). A room the record moves a row out of frames first, its departures and the rest of its
/// projection in its one frame, so the arrival of that row elsewhere names that frame's digest; a
/// room the record writes nothing of frames nothing.
pub fn frames(
    streams: &mut [&mut Stream],
    (push, written, held): Record<'_>,
    ours: &Ours<'_>,
    frame: &mut Framer<'_>,
) {
    let mut departed: BTreeMap<(String, String), [u8; 32]> = BTreeMap::new();
    let mut framed: BTreeSet<usize> = BTreeSet::new();
    for leaving in [true, false] {
        for (at, stream) in streams.iter_mut().enumerate() {
            if framed.contains(&at) {
                continue;
            }
            let ours = |table: &str, row: &str, value: Option<&Value>| ours(at, table, row, value);
            let mut named = stream.departures(push, &ours);
            if leaving == named.is_empty() {
                continue;
            }
            framed.insert(at);
            let left: Vec<(String, String)> = named
                .iter()
                .map(|departure| (departure.table.clone(), departure.row.clone()))
                .collect();
            named.extend(stream.project((push, written, held), &ours));
            if named.is_empty() {
                continue;
            }
            stream.arrivals(&departed, &mut named);
            let Some(digest) = frame(at, stream, &named) else {
                continue;
            };
            for row in left {
                departed.insert(row, digest);
            }
        }
    }
}

/// docs/spec/sync/peers.yaml, Projected: the cells of one room's rows, each a fold unit's: a row's
/// plain fields one unit, each collaborative field its own. Each end numbers them in the order it
/// meets them, so the wire names them and each end maps the names to its own numbers. A number
/// and its name go once the room holds nothing at them ([`storage::room::Room::evict`]), so the
/// names held are those of the cells undecided frames write, never the room's history. Names
/// stay strings, not `Names` ordinals: a take numbers its cells holding no store, and an ordinal is
/// a store write.
#[derive(Default)]
pub struct Cells {
    pub(super) units: BTreeMap<UnitName, u32>,
    pub(super) unit_names: BTreeMap<u32, UnitName>,
    pub(super) numbers: BTreeMap<Name, (u32, u32)>,
    /// Each cell's name by its number, whether its unit is a collaborative field's own, and the
    /// row's epoch it is a cell of (docs/spec/sync/peers.yaml, Departed).
    pub(super) names: BTreeMap<u32, (String, String, String, bool, Option<Epoch>)>,
    next_unit: u32,
    next_cell: u32,
}

impl Cells {
    pub(super) fn unit(
        &mut self,
        table: &str,
        row: &str,
        field: Option<&str>,
        epoch: Option<Epoch>,
    ) -> u32 {
        let name = (
            table.to_owned(),
            row.to_owned(),
            field.map(str::to_owned),
            epoch,
        );
        if let Some(unit) = self.units.get(&name) {
            return *unit;
        }
        let unit = self.next_unit;
        self.next_unit = self.next_unit.saturating_add(1);
        self.unit_names.insert(unit, name.clone());
        self.units.insert(name, unit);
        unit
    }

    /// The cells and units `evicted` named let go.
    pub(super) fn forget(&mut self, (cells, units): (Vec<u32>, Vec<u32>)) {
        for cell in cells {
            if let Some((table, row, field, _, epoch)) = self.names.remove(&cell) {
                self.numbers.remove(&(table, row, field, epoch));
            }
        }
        for unit in units {
            if let Some(name) = self.unit_names.remove(&unit) {
                self.units.remove(&name);
            }
        }
    }

    /// The fold units of the row `(table, row)` it numbers, each by its collaborative field (none
    /// for the row's plain fields) and epoch.
    pub(super) fn row_units<'a>(
        &'a self,
        table: &'a str,
        row: &'a str,
    ) -> impl Iterator<Item = (&'a Option<String>, Option<Epoch>, u32)> + 'a {
        self.units
            .range((table.to_owned(), row.to_owned(), None, None)..)
            .take_while(move |((at, id, ..), _)| at == table && id == row)
            .map(|((.., field, epoch), unit)| (field, *epoch, *unit))
    }

    /// The cells of the row `(table, row)` it numbers, each by its field, epoch and number, and
    /// whether its unit is a collaborative field's own.
    pub(super) fn row_cells<'a>(
        &'a self,
        table: &'a str,
        row: &'a str,
    ) -> impl Iterator<Item = (&'a String, Option<Epoch>, u32, bool)> + 'a {
        self.numbers
            .range((table.to_owned(), row.to_owned(), String::new(), None)..)
            .take_while(move |((at, id, ..), _)| at == table && id == row)
            .filter_map(|((.., field, epoch), (_, cell))| {
                Some((field, *epoch, *cell, self.names.get(cell)?.3))
            })
    }

    /// How many cells and units it names.
    #[must_use]
    pub fn resident(&self) -> usize {
        self.names.len() + self.unit_names.len()
    }

    pub(super) fn cell(
        &mut self,
        table: &str,
        row: &str,
        field: &str,
        own: bool,
        epoch: Option<Epoch>,
    ) -> (u32, u32) {
        let key = (table.to_owned(), row.to_owned(), field.to_owned(), epoch);
        let held = self.numbers.get(&key).copied();
        if let Some((unit, cell)) = held
            && self.unit_names.contains_key(&unit)
        {
            return (unit, cell);
        }
        let unit = self.unit(table, row, own.then_some(field), epoch);
        // A name the room held nothing at kept its number while its unit went: it takes the
        // unit's number now, which a landing's marks are indexed under.
        if let Some((_, cell)) = held {
            self.numbers.insert(key, (unit, cell));
            return (unit, cell);
        }
        let cell = self.next_cell;
        self.next_cell = self.next_cell.saturating_add(1);
        self.numbers.insert(key, (unit, cell));
        self.names.insert(
            cell,
            (
                table.to_owned(),
                row.to_owned(),
                field.to_owned(),
                own,
                epoch,
            ),
        );
        (unit, cell)
    }

    /// The number of the cell `(table, row, field)` in `epoch`, where this end numbered it.
    pub(super) fn number(
        &self,
        table: &str,
        row: &str,
        field: &str,
        epoch: Option<Epoch>,
    ) -> Option<u32> {
        self.numbers
            .get(&(table.to_owned(), row.to_owned(), field.to_owned(), epoch))
            .map(|(_, cell)| *cell)
    }

    /// One write by its cell's name, the epoch it is in stated; none for a cell this end never
    /// numbered.
    pub(super) fn name(&self, write: &Write) -> Option<Named> {
        let (table, row, field, own, epoch) = self.names.get(&write.cell)?;
        Some(Named {
            table: table.clone(),
            row: row.clone(),
            field: field.clone(),
            own: *own,
            effect: write.effect,
            epoch: *epoch,
            motion: Motion::Stay,
            value: None,
        })
    }

    /// `writes` by their cells' names; a write of a cell this end never numbered names nothing.
    #[must_use]
    pub fn named(&self, writes: &[Write]) -> Vec<Named> {
        writes.iter().filter_map(|write| self.name(write)).collect()
    }

    /// `named` by this end's numbers, each in the epoch it states, numbering a cell it meets first.
    pub fn numbered(&mut self, named: &[Named]) -> Vec<Write> {
        named
            .iter()
            .map(|write| {
                let (unit, cell) = self.cell(
                    &write.table,
                    &write.row,
                    &write.field,
                    write.own,
                    write.epoch,
                );
                Write {
                    unit,
                    cell,
                    effect: write.effect,
                }
            })
            .collect()
    }

    /// A record's room frame writes: what its run wrote, `written`, of rows `ours` answers are
    /// this room's, given the row's whole image in `push` where the record holds it, and nothing of
    /// another table or room (docs/spec/sync/peers.yaml, Effects). Each plain field it set resets
    /// its cell with its value and each it unset with none, an inserted row its row cell with its
    /// image, a deleted row its row cell, and a collaborative field's rows its field's cell, each
    /// carrying its field-log row; a held field's record carries its writer, its counter and its
    /// rows as `held` spells them, by `push.held`'s order (Ranked).
    #[must_use]
    pub fn project(
        &self,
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
