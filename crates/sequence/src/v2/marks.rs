//! Rich text marks (architecture v2 §4.2): a mark is a framed range of the text with a key and a
//! value, and at the head one op per interval, assigned in a mark view tree of maximal stretches
//! by split, replace and join. Wave 3 (`marks`) builds the mark view tree and its placement; this
//! module holds the forms and their bytes.

use value::{Reader, Refusal, Value, Writer as Bytes};

use super::codec;
use super::resolve::{Interval, Range};

/// `0x03 range lp(key) opt(value)`: the scalars its author marked.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkEdit {
    pub range: Range,
    pub key: String,
    pub value: Option<Value>,
}

/// `0x03 interval lp(key) opt(value)`: one head interval of a mark.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkOp {
    pub interval: Interval,
    pub key: String,
    pub value: Option<Value>,
}

impl MarkEdit {
    pub const TAG: u8 = 0x03;

    pub fn write(&self, out: &mut Bytes) {
        out.byte(Self::TAG);
        self.range.write(out);
        out.str(&self.key);
        codec::opt_value(out, self.value.as_ref());
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            range: Range::read(reader)?,
            key: reader.str()?,
            value: codec::read_opt_value(reader)?,
        })
    }
}

impl MarkOp {
    pub fn write(&self, out: &mut Bytes) {
        out.byte(MarkEdit::TAG);
        self.interval.write(out);
        out.str(&self.key);
        codec::opt_value(out, self.value.as_ref());
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            interval: Interval::read(reader)?,
            key: reader.str()?,
            value: codec::read_opt_value(reader)?,
        })
    }
}
