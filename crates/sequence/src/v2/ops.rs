//! The record and canonical forms of every kind (docs/spec/fields/merge.yaml, Resolved): an edit or
//! op names its container by its path (`step*`; the field's root is the empty path, so a text's
//! bytes are a container varint of 0, as before), then its kind's form. A record's edits are
//! resolved identities; an entry's ops are id form, with ranks gone from the wire. A drop (`0x0F
//! count (first u64(len))*`) takes id runs out of every view at its entry's seq
//! (docs/spec/fields/drops.yaml, Drop). Every id is spelled among its message's (`codec::Writers`).

use value::{Reader, Refusal, Writer as Bytes};

use crate::id::Id;
use crate::op::{Path, Step};

use super::codec::Writers;
use super::keyed::KeyedEdit;
use super::list::{ListEdit, ListOp};
use super::marks::{MarkEdit, MarkOp};
use super::text::{TextEdit, TextOp};

#[derive(Clone, Debug, PartialEq)]
pub enum EditForm {
    Text(TextEdit),
    Mark(MarkEdit),
    List(ListEdit),
    Keyed(KeyedEdit),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub path: Path,
    pub form: EditForm,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpForm {
    Text(TextOp),
    Mark(MarkOp),
    List(ListOp),
    Keyed(KeyedEdit),
    Drop(Vec<(Id, u32)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub path: Path,
    pub form: OpForm,
}

const DROP: u8 = 0x0F;

impl Edit {
    /// The edit, its path's and form's ids among the message's (`ids`).
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        Step::write(&self.path, out, ids);
        match &self.form {
            EditForm::Text(edit) => edit.write(out, ids),
            EditForm::Mark(edit) => edit.write(out, ids),
            EditForm::List(edit) => edit.write(out, ids),
            EditForm::Keyed(edit) => edit.write(out),
        }
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        let path = Step::read(reader, ids)?;
        let at = reader.at();
        let tag = reader.byte()?;
        let form = match tag {
            TextEdit::INSERT | TextEdit::DELETE => {
                EditForm::Text(TextEdit::read(tag, reader, ids)?)
            }
            MarkEdit::TAG => EditForm::Mark(MarkEdit::read(reader, ids)?),
            ListEdit::PLACE | ListEdit::RETRACT | ListEdit::MOVE => {
                EditForm::List(ListEdit::read(tag, reader, ids)?)
            }
            KeyedEdit::ASSIGN..=KeyedEdit::CLEAR => EditForm::Keyed(KeyedEdit::read(tag, reader)?),
            _ => return Err(reader.refusal_at(at, "an edit")),
        };
        Ok(Self { path, form })
    }

    /// The ids it mints in the record's one walk.
    #[must_use]
    pub fn minted(&self) -> u64 {
        match &self.form {
            EditForm::Text(edit) => edit.minted(),
            EditForm::List(edit) => edit.minted(),
            EditForm::Mark(_) | EditForm::Keyed(_) => 0,
        }
    }
}

impl Op {
    /// The op, its path's and form's ids among the message's (`ids`).
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        Step::write(&self.path, out, ids);
        match &self.form {
            OpForm::Text(op) => op.write(out, ids),
            OpForm::Mark(op) => op.write(out, ids),
            OpForm::List(op) => op.write(out, ids),
            OpForm::Keyed(op) => op.write(out),
            OpForm::Drop(runs) => {
                out.byte(DROP);
                out.count(runs.len());
                for (first, len) in runs {
                    ids.id(out, first);
                    out.u64(u64::from(*len));
                }
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        let path = Step::read(reader, ids)?;
        let at = reader.at();
        let tag = reader.byte()?;
        let form = match tag {
            TextEdit::INSERT | TextEdit::DELETE => OpForm::Text(TextOp::read(tag, reader, ids)?),
            MarkEdit::TAG => OpForm::Mark(MarkOp::read(reader, ids)?),
            ListEdit::PLACE | ListEdit::RETRACT | ListEdit::UNPLACE => {
                OpForm::List(ListOp::read(tag, reader, ids)?)
            }
            KeyedEdit::ASSIGN..=KeyedEdit::CLEAR => OpForm::Keyed(KeyedEdit::read(tag, reader)?),
            DROP => {
                let count = reader.count()?;
                let mut runs = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    let first = ids.read_id(reader)?;
                    let at = reader.at();
                    let len = u32::try_from(reader.u64()?)
                        .map_err(|_| reader.refusal_at(at, "a run length"))?;
                    runs.push((first, len));
                }
                OpForm::Drop(runs)
            }
            _ => return Err(reader.refusal_at(at, "an op")),
        };
        Ok(Self { path, form })
    }

    /// The op alone, a message of its own.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out, &mut Writers::default());
        out.finish()
    }
}
