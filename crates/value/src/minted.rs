use crate::{Fault, Hex, Reader, Refusal, Tag, Writer};

/// A document id the device mints, `<table>|<36 lowercase hex>`: a table name that is not empty
/// and holds no `|`, then the sixteen bytes its first 32 digits spell, the first digit the high
/// nibble of the first byte, then two check bytes, a Fletcher-16 of the table's UTF-8 and the
/// sixteen bytes ([`Self::check`]), so text no device minted, or one minted for another table, is
/// never read as one. The value encoding writes every string of this shape as [`Tag::ID`], its
/// table as text and then its sixteen bytes, and no other way. TypeScript's `Minted`
/// (`lib/minted.ts`) is the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minted<'a> {
    pub table: &'a str,
    pub bits: [u8; 16],
}

impl<'a> Minted<'a> {
    /// The hex digits after the table and its `|`: the sixteen bytes, then the two check bytes.
    const DIGITS: usize = 36;

    /// The id `text` spells, or `None` for text of any other shape or whose check fails.
    #[must_use]
    pub fn decode(text: &'a str) -> Option<Self> {
        let split = text.len().checked_sub(Self::DIGITS + 1)?;
        if split == 0 || text.as_bytes()[split] != b'|' {
            return None;
        }
        let digits = Hex::array::<18>(&text[split + 1..])?;
        let table = &text[..split];
        let (bits, check) = digits.split_first_chunk::<16>()?;
        let id = Self { table, bits: *bits };
        (!table.contains('|') && *check == id.check()).then_some(id)
    }

    /// The two check bytes: Fletcher-16 of the table's UTF-8 then the sixteen bytes, its low sum
    /// first, as `Hosted` checks a hosted id's bytes.
    #[must_use]
    pub fn check(&self) -> [u8; 2] {
        let (mut low, mut high) = (0u8, 0u8);
        for &byte in self.table.as_bytes().iter().chain(&self.bits) {
            low = low.wrapping_add(byte);
            high = high.wrapping_add(low);
        }
        [low, high]
    }

    /// The four digits that spell [`Self::check`], the last of the id's text.
    #[must_use]
    pub fn check_digits(&self) -> [u8; 4] {
        let mut out = [0u8; 4];
        out.copy_from_slice(
            Hex::digits(&self.check())
                .as_flattened()
                .as_str()
                .as_bytes(),
        );
        out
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
        out.push_str(Hex::digits(&self.bits).as_flattened().as_str());
        out.push_str(Hex::digits(&self.check()).as_flattened().as_str());
    }

    /// The size Convex measures of the string the id spells, of a table `table` bytes long.
    #[must_use]
    pub const fn size(table: usize) -> usize {
        2 + table + 1 + Self::DIGITS
    }
}
