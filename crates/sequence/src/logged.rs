//! A record's write of one field as the deployment logs it (docs/spec/runtime/limits/fields.yaml,
//! Logged): one row of its batch's log page, which is one Convex document, measured as Convex
//! measures it (`DocumentSize`). The row holds the entry (its envelope and the ops placed, none
//! larger than the edits they place but a placement's, whose items each carry their key) and the
//! record's edits, a text's insert texts left to the entry. A write whose row could pass
//! `documentBytes` on a page of its own, or that places more items than one Convex array holds
//! (docs/spec/runtime/limits/fields.yaml, Items), is refused when it is authored, on the device and
//! in the deployment's compile alike. `src/sequence/logged.ts` is the same.

use value::Limits;

use crate::error::Error;
use crate::v2::list::ListEdit;
use crate::v2::text::TextEdit;
use crate::v2::{Edit, EditForm};

/// A key and its terminator, as a document holds it.
const fn key(name: &str) -> u64 {
    name.len() as u64 + 1
}

const NUMBER: u64 = 9;
const OBJECT: u64 = 2;
const fn bytes(len: u64) -> u64 {
    2 + len
}
/// A writer's bytes.
const WRITER: u64 = 17;
/// A field's lineage name: 32 bytes in hex.
const FIELD: u64 = 64;

/// A log page holding no rows: `field`, `first`, `last`, `rows`, its `_id` (the longest a hosted
/// id takes) and `_creationTime`.
const PAGE: u64 = OBJECT
    + key("field")
    + bytes(FIELD)
    + key("first")
    + NUMBER
    + key("last")
    + NUMBER
    + key("rows")
    + OBJECT
    + 4
    + 2
    + Limits::LONGEST_ID as u64
    + 14
    + NUMBER;

/// A row with every key a record's row takes, its `changes` and `entry` empty.
const ROW: u64 = OBJECT
    + key("seq")
    + NUMBER
    + key("base")
    + NUMBER
    + key("writer")
    + bytes(WRITER)
    + key("counter")
    + NUMBER
    + key("head")
    + OBJECT
    + key("writer")
    + bytes(WRITER)
    + key("counter")
    + NUMBER
    + key("changes")
    + bytes(0)
    + key("pin")
    + NUMBER
    + key("clock")
    + NUMBER
    + key("entry")
    + bytes(0);

/// An entry's envelope: seq, writer, counter, a Head's record, its root, and its count of
/// old-form ops; its ops' count and bytes are the edits'.
const ENTRY: u64 = 8 + WRITER + 8 + (1 + WRITER + 8) + (1 + 32) + 1;

/// What an item of a placement takes in the entry past its value, at most: its tag, its key's
/// writer slot (a record's edits name fewer than 2^14 writers, `recordCommands` and three ids an
/// edit) and its key's clock step from the last the message spelled for the writer (a zigzag of
/// less than 2^54, eight bytes).
const ITEM: u64 = 1 + 2 + 8;

/// The bytes a length prefix of `len` takes.
fn prefix(len: u64) -> u64 {
    let mut bytes = 1;
    let mut rest = len >> 7;
    while rest > 0 {
        bytes += 1;
        rest >>= 7;
    }
    bytes
}

pub struct Logged;

impl Logged {
    /// Refuses `edits`, a record's write of one field of a text (`text`) or another kind, whose
    /// log row could pass `documentBytes`, or which places more than `arrayItems` items:
    /// `limitExceeded`, naming the bound.
    pub fn check(text: bool, edits: &[Edit]) -> Result<(), Error> {
        let written = u64::try_from(crate::op::Edits::resolved_size(edits)).unwrap_or(u64::MAX);
        let mut kept = written;
        let mut placed = 0u64;
        for edit in edits {
            match &edit.form {
                EditForm::Text(TextEdit::Insert { text: inserted, .. }) if text => {
                    let len = u64::try_from(inserted.len()).unwrap_or(u64::MAX);
                    kept = kept.saturating_sub(prefix(len) + len - 1);
                }
                EditForm::List(ListEdit::Place { values, .. }) => {
                    placed = placed.saturating_add(u64::try_from(values.len()).unwrap_or(u64::MAX));
                }
                _ => {}
            }
        }
        if placed > Limits::ARRAY_ITEMS as u64 {
            return Err(Error::limit(format!(
                "a record's write of a field places more than {} items",
                Limits::ARRAY_ITEMS
            )));
        }
        let grown = placed.saturating_mul(ITEM);
        let row = PAGE + ROW + ENTRY + written.saturating_add(kept).saturating_add(grown);
        if row > Limits::DOCUMENT_BYTES as u64 {
            return Err(Error::limit(format!(
                "a record's write of a field is more than {} bytes as the log keeps it",
                Limits::DOCUMENT_BYTES
            )));
        }
        Ok(())
    }
}
