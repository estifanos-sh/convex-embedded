use crate::{Fault, Hex, Reader, Refusal, Tag, Writer};

/// A document id the device mints, `<table>|<32 lowercase hex>`: a table name that is not empty
/// and holds no `|`, then the sixteen bytes its digits spell, the first digit the high nibble of
/// the first byte. The value encoding writes every string of this shape as [`Tag::ID`], its table
/// as text and then its sixteen bytes, and no other way. TypeScript's `Minted` (`lib/minted.ts`)
/// is the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minted<'a> {
    pub table: &'a str,
    pub bits: [u8; 16],
}

impl<'a> Minted<'a> {
    /// The hex digits after the table and its `|`.
    const DIGITS: usize = 32;

    /// The id `text` spells, or `None` for text of any other shape.
    #[must_use]
    pub fn decode(text: &'a str) -> Option<Self> {
        let split = text.len().checked_sub(Self::DIGITS + 1)?;
        if split == 0 || text.as_bytes()[split] != b'|' {
            return None;
        }
        let bits = Hex::array::<16>(&text[split + 1..])?;
        let table = &text[..split];
        (!table.contains('|')).then_some(Self { table, bits })
    }

    /// The id that follows [`Tag::ID`] in `input`: its table and its sixteen bytes. A table no
    /// id names, empty or holding a `|`, would spell a string of another shape a second way.
    pub fn read(input: &mut Reader<'a>) -> Result<Self, Refusal> {
        let at = input.at();
        let table = input.text()?;
        if table.is_empty() || table.contains('|') {
            return Err(Refusal {
                at,
                expected: "a minted id's table",
                fault: Fault::NonCanonical,
            });
        }
        Ok(Self {
            table,
            bits: input.array::<16>()?,
        })
    }

    pub fn write(&self, out: &mut Writer) {
        out.byte(Tag::ID);
        out.str(self.table);
        out.raw(&self.bits);
    }

    /// The text the id spells.
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.table.len() + 1 + Self::DIGITS);
        self.push(&mut text);
        text
    }

    /// Appends the text the id spells to `out`.
    pub fn push(&self, out: &mut String) {
        out.push_str(self.table);
        out.push('|');
        for &byte in &self.bits {
            Hex::push(out, byte);
        }
    }

    /// The size Convex measures of the string the id spells, of a table `table` bytes long.
    #[must_use]
    pub const fn size(table: usize) -> usize {
        2 + table + 1 + Self::DIGITS
    }
}
