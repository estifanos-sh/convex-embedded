use std::collections::{BTreeMap, HashMap, HashSet};

use sequence::{
    Canon, Container, Edit, Fix, Id, Kind, Own, Placement, Row, Seq, State, Writer, WRITER,
};
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::meta::Meta;

/// A field's whole state and its canonical entries as the store keeps them for every kind but a
/// plain text: in the strict codec, maps and sets in key order, so equal states write equal bytes.
pub(crate) struct Codec;

const CONTAINERS: u64 = 6;

impl Codec {
    fn id(id: &Id, out: &mut Bytes) {
        out.raw(&id.bytes());
    }

    fn parent(parent: Option<&Id>, out: &mut Bytes) {
        out.option(parent, &mut |out, id| Self::id(id, out));
    }

    fn read_parent(reader: &mut Reader<'_>) -> Result<Option<Id>, Refusal> {
        reader.option(&mut Meta::read_id)
    }

    /// `state`'s bytes, its kind left to the field's meta.
    pub(crate) fn state(state: &State) -> Vec<u8> {
        let mut out = Bytes::new();
        out.count(state.boxes.len());
        for (path, container) in &state.boxes {
            out.bytes(path);
            Self::container(container, &mut out);
        }
        let mut retracted: Vec<&Id> = state.retracted.iter().collect();
        retracted.sort();
        out.count(retracted.len());
        for id in retracted {
            Self::id(id, &mut out);
        }
        out.finish()
    }

    fn container(container: &Container, out: &mut Bytes) {
        match container {
            Container::Text(chars) => {
                out.byte(0);
                out.count(chars.len());
                for char in chars {
                    Self::id(&char.id, out);
                    out.u32(u32::from(char.ch));
                    out.count(char.marks.len());
                    for (key, value) in &char.marks {
                        out.str(key);
                        value.write(out);
                    }
                }
            }
            Container::Seq(seq) => {
                out.byte(1);
                out.count(seq.lists.len());
                for (parent, atoms) in &seq.lists {
                    Self::parent(parent.as_ref(), out);
                    out.count(atoms.len());
                    for atom in atoms {
                        Self::id(&atom.id, out);
                        out.u64(atom.tag.0);
                        out.u32(atom.tag.1);
                    }
                }
                let mut at: Vec<(&Id, &Vec<Option<Id>>)> = seq.at.iter().collect();
                at.sort_by_key(|(id, _)| **id);
                out.count(at.len());
                for (id, parents) in at {
                    Self::id(id, out);
                    out.count(parents.len());
                    for parent in parents {
                        Self::parent(parent.as_ref(), out);
                    }
                }
                let mut values: Vec<(&Id, &Value)> = seq.values.iter().collect();
                values.sort_by_key(|(id, _)| **id);
                out.count(values.len());
                for (id, value) in values {
                    Self::id(id, out);
                    value.write(out);
                }
            }
            Container::Map(fields) => {
                out.byte(2);
                Value::Object(fields.clone()).write(out);
            }
            Container::Set(members) => {
                out.byte(3);
                out.count(members.len());
                for (key, value) in members {
                    out.bytes(key);
                    value.write(out);
                }
            }
            Container::Count(count) => {
                out.byte(4);
                out.f64(*count);
            }
            Container::Cell(value) => {
                out.byte(5);
                out.option(value.as_ref(), &mut |out, value| value.write(out));
            }
        }
    }

    pub(crate) fn read_state(kind: &Kind, bytes: &[u8]) -> Result<State, Refusal> {
        let mut reader = Reader::new(bytes);
        let mut boxes = BTreeMap::new();
        for _ in 0..reader.count()? {
            let path = reader.bytes()?;
            boxes.insert(path, Self::read_container(&mut reader)?);
        }
        let mut retracted = HashSet::new();
        for _ in 0..reader.count()? {
            retracted.insert(Meta::read_id(&mut reader)?);
        }
        reader.finish()?;
        Ok(State {
            kind: kind.clone(),
            boxes,
            retracted,
        })
    }

    fn read_container(reader: &mut Reader<'_>) -> Result<Container, Refusal> {
        Ok(match reader.tag(CONTAINERS)? {
            0 => {
                let count = reader.count()?;
                let mut chars = Vec::with_capacity(count);
                for _ in 0..count {
                    let id = Meta::read_id(reader)?;
                    let at = reader.at();
                    let ch = char::from_u32(reader.u32()?)
                        .ok_or_else(|| reader.refusal_at(at, "a scalar"))?;
                    let mut marks = BTreeMap::new();
                    for _ in 0..reader.count()? {
                        marks.insert(reader.str()?, Value::read(reader)?);
                    }
                    chars.push(sequence::Char { id, ch, marks });
                }
                Container::Text(chars)
            }
            1 => {
                let mut seq = Seq::default();
                for _ in 0..reader.count()? {
                    let parent = Self::read_parent(reader)?;
                    let count = reader.count()?;
                    let mut atoms = Vec::with_capacity(count);
                    for _ in 0..count {
                        atoms.push(Placement {
                            id: Meta::read_id(reader)?,
                            tag: (reader.u64()?, reader.u32()?),
                        });
                    }
                    seq.lists.insert(parent, atoms);
                }
                let mut at = HashMap::new();
                for _ in 0..reader.count()? {
                    let id = Meta::read_id(reader)?;
                    let mut parents = Vec::new();
                    for _ in 0..reader.count()? {
                        parents.push(Self::read_parent(reader)?);
                    }
                    at.insert(id, parents);
                }
                seq.at = at;
                for _ in 0..reader.count()? {
                    let id = Meta::read_id(reader)?;
                    seq.values.insert(id, Value::read(reader)?);
                }
                Container::Seq(seq)
            }
            2 => {
                let at = reader.at();
                match Value::read(reader)? {
                    Value::Object(fields) => Container::Map(fields),
                    _ => return Err(reader.refusal_at(at, "a map's fields")),
                }
            }
            3 => {
                let mut members = BTreeMap::new();
                for _ in 0..reader.count()? {
                    members.insert(reader.bytes()?, Value::read(reader)?);
                }
                Container::Set(members)
            }
            4 => Container::Count(reader.f64()?),
            _ => Container::Cell(reader.option(&mut |reader| Value::read(reader))?),
        })
    }

    fn own(own: &Own, out: &mut Bytes) {
        out.u64(own.counter);
        out.u64(own.base);
        out.u64(own.clock);
        out.raw(&own.writer.0);
        Edit::write_all(&own.edits, out);
        out.count(own.fixes.len());
        for fix in &own.fixes {
            fix.write(out);
        }
    }

    fn read_own(reader: &mut Reader<'_>) -> Result<Own, Refusal> {
        let counter = reader.u64()?;
        let base = reader.u64()?;
        let clock = reader.u64()?;
        let writer = Writer(reader.array::<WRITER>()?);
        let edits = Edit::read_all(reader)?;
        let mut fixes = Vec::new();
        for _ in 0..reader.count()? {
            fixes.push(Fix::read(reader)?);
        }
        Ok(Own {
            counter,
            base,
            clock,
            writer,
            edits,
            fixes,
            resolved: Vec::new(),
        })
    }

    /// A canonical entry as a branch reads it: its ops, and its record as authored when it is
    /// this replica's and merged.
    pub(crate) fn row(row: &Row) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(row.seq);
        out.raw(&row.writer.0);
        out.u64(row.counter);
        out.count(row.ops.len());
        for canon in &row.ops {
            canon.write(&mut out);
        }
        out.option(row.head_of.as_ref(), &mut |out, (writer, counter)| {
            out.raw(&writer.0);
            out.u64(*counter);
        });
        out.option(row.own.as_ref(), &mut |out, own| Self::own(own, out));
        out.finish()
    }

    pub(crate) fn read_row(bytes: &[u8]) -> Result<Row, Refusal> {
        let mut reader = Reader::new(bytes);
        let seq = reader.u64()?;
        let writer = Writer(reader.array::<WRITER>()?);
        let counter = reader.u64()?;
        let count = reader.count()?;
        let mut ops = Vec::with_capacity(count);
        for _ in 0..count {
            ops.push(Canon::read(&mut reader)?);
        }
        let head_of =
            reader.option(&mut |reader| Ok((Writer(reader.array::<WRITER>()?), reader.u64()?)))?;
        let own = reader.option(&mut Self::read_own)?;
        reader.finish()?;
        Ok(Row {
            seq,
            writer,
            counter,
            head_of,
            ops,
            own,
        })
    }
}
