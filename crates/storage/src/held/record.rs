//! A pending record of the held field: the inserts it placed, each by the cell its first char
//! followed, and the cells it deletes, by identity (wmint2.md C1).

use sequence::chunk::codec;
use sequence::chunk::key::Run;
use sequence::chunk::text::Span;
use value::Writer as Bytes;

use super::view::Handle;

/// The cell an insert followed when it was authored: none, a key, or a local char of an earlier
/// record. An insert is placed right after it, so replaying records in counter order over the
/// head rebuilds the order the edits made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Key(Run, i64),
    Local(i64, u32),
}

#[derive(Clone, Debug)]
pub struct Insert {
    pub anchor: Anchor,
    /// The record's index of its first char.
    pub index: u32,
    pub len: u32,
    /// Its first char's cell in the view, which holds its text.
    pub handle: Handle,
}

/// Consecutive cells a delete names: keys of one run, or local chars of one record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Key(Run, i64, u64),
    Local(i64, u32, u64),
}

/// A delete's cells: the first one's handle in the view and their identity when it was authored.
#[derive(Clone, Debug)]
pub struct Delete {
    pub handle: Handle,
    pub len: u32,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Local,
    Minted,
    Sent,
}

#[derive(Clone, Debug)]
pub struct Record {
    pub counter: i64,
    pub inserts: Vec<Insert>,
    pub deletes: Vec<Delete>,
    pub phase: Phase,
    /// Its row once a call minted it: its deletes, then its insert's spans.
    pub row: Vec<sequence::chunk::op::Op>,
}

impl Record {
    #[must_use]
    pub const fn new(counter: i64) -> Self {
        Self {
            counter,
            inserts: Vec::new(),
            deletes: Vec::new(),
            phase: Phase::Local,
            row: Vec::new(),
        }
    }

    /// Chars its inserts hold.
    #[must_use]
    pub fn chars(&self) -> u32 {
        self.inserts.iter().map(|insert| insert.len).sum()
    }

    /// The handle of its char `index`.
    #[must_use]
    pub fn handle(&self, index: u32) -> Option<Handle> {
        self.inserts.iter().find_map(|insert| {
            (index >= insert.index && index < insert.index + insert.len)
                .then(|| insert.handle + (index - insert.index))
        })
    }
}

impl Record {
    /// The record as its row holds it while unsent: each insert's anchor and chars, each delete's
    /// cells (`record = zig(counter) uv(inserts) (anchor lp(text))* uv(deletes) target*`), the
    /// chars read from the view by `text`.
    #[must_use]
    pub fn encode(&self, text: &dyn Fn(Handle, u32) -> String) -> Vec<u8> {
        let mut out = Bytes::new();
        out.i64(self.counter);
        out.count(self.inserts.len());
        for insert in &self.inserts {
            match &insert.anchor {
                Anchor::Start => out.u32(0),
                Anchor::Key(run, off) => {
                    out.u32(1);
                    key(&mut out, run, *off, 1);
                }
                Anchor::Local(record, index) => {
                    out.u32(2);
                    out.i64(*record);
                    out.u32(*index);
                }
            }
            out.str(&text(insert.handle, insert.len));
        }
        out.count(self.deletes.len());
        for delete in &self.deletes {
            match &delete.target {
                Target::Key(run, off, len) => {
                    out.u32(0);
                    key(&mut out, run, *off, *len);
                }
                Target::Local(record, index, len) => {
                    out.u32(1);
                    out.i64(*record);
                    out.u32(*index);
                    out.u64(*len);
                }
            }
        }
        out.finish()
    }
}

fn key(out: &mut Bytes, run: &Run, off: i64, len: u64) {
    codec::spans(
        out,
        &[Span {
            run: Run::clone(run),
            off,
            len: usize::try_from(len).unwrap_or(usize::MAX),
        }],
    );
}
