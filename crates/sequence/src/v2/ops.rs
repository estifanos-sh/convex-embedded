//! The record and canonical forms of every kind (architecture v2 §4, §7): an edit or op names its
//! container by the field's handle for it, then its kind's form. A record's edits are resolved
//! identities; an entry's ops are id form, with ranks gone from the wire. A drop
//! (`0x0F count (first u64(len))*`) takes id runs out of every view at its entry's seq (§8.3).

use value::{Reader, Refusal, Writer as Bytes};

use crate::id::Id;

use super::codec;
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
    pub container: u32,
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
    pub container: u32,
    pub form: OpForm,
}

const DROP: u8 = 0x0F;

impl Edit {
    pub fn write(&self, out: &mut Bytes) {
        out.u64(u64::from(self.container));
        match &self.form {
            EditForm::Text(edit) => edit.write(out),
            EditForm::Mark(edit) => edit.write(out),
            EditForm::List(edit) => edit.write(out),
            EditForm::Keyed(edit) => edit.write(out),
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let container = container(reader)?;
        let at = reader.at();
        let tag = reader.byte()?;
        let form = match tag {
            TextEdit::INSERT | TextEdit::DELETE => EditForm::Text(TextEdit::read(tag, reader)?),
            MarkEdit::TAG => EditForm::Mark(MarkEdit::read(reader)?),
            ListEdit::PLACE | ListEdit::RETRACT | ListEdit::MOVE => {
                EditForm::List(ListEdit::read(tag, reader)?)
            }
            KeyedEdit::ASSIGN..=KeyedEdit::CLEAR => EditForm::Keyed(KeyedEdit::read(tag, reader)?),
            _ => return Err(reader.refusal_at(at, "an edit")),
        };
        Ok(Self { container, form })
    }

    /// The ids it mints in the record's one walk (§7).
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
    pub fn write(&self, out: &mut Bytes) {
        out.u64(u64::from(self.container));
        match &self.form {
            OpForm::Text(op) => op.write(out),
            OpForm::Mark(op) => op.write(out),
            OpForm::List(op) => op.write(out),
            OpForm::Keyed(op) => op.write(out),
            OpForm::Drop(runs) => {
                out.byte(DROP);
                out.count(runs.len());
                for (first, len) in runs {
                    codec::id(out, first);
                    out.u64(u64::from(*len));
                }
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let container = container(reader)?;
        let at = reader.at();
        let tag = reader.byte()?;
        let form = match tag {
            TextEdit::INSERT | TextEdit::DELETE => OpForm::Text(TextOp::read(tag, reader)?),
            MarkEdit::TAG => OpForm::Mark(MarkOp::read(reader)?),
            ListEdit::PLACE | ListEdit::RETRACT | ListEdit::UNPLACE => {
                OpForm::List(ListOp::read(tag, reader)?)
            }
            KeyedEdit::ASSIGN..=KeyedEdit::CLEAR => OpForm::Keyed(KeyedEdit::read(tag, reader)?),
            DROP => {
                let count = reader.count()?;
                let mut runs = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    let first = codec::read_id(reader)?;
                    let at = reader.at();
                    let len = u32::try_from(reader.u64()?)
                        .map_err(|_| reader.refusal_at(at, "a run length"))?;
                    runs.push((first, len));
                }
                OpForm::Drop(runs)
            }
            _ => return Err(reader.refusal_at(at, "an op")),
        };
        Ok(Self { container, form })
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }
}

fn container(reader: &mut Reader<'_>) -> Result<u32, Refusal> {
    let at = reader.at();
    u32::try_from(reader.u64()?).map_err(|_| reader.refusal_at(at, "a container"))
}
