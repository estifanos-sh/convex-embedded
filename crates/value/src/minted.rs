use crate::{Fault, Hex, Reader, Refusal, Tag, Writer};

/// docs/spec/storage/ids.md, Minted; docs/spec/runtime/value.yaml, Encoded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Minted<'a> {
    pub table: &'a str,
    pub bits: [u8; 16],
}

impl<'a> Minted<'a> {
    /// docs/spec/storage/ids.md, Minted
    const DIGITS: usize = 36;

    /// docs/spec/storage/ids.md, Minted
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

    /// docs/spec/storage/ids.md, Minted
    #[must_use]
    pub const fn length(&self) -> usize {
        self.table.len() + 1 + Self::DIGITS
    }

    /// docs/spec/storage/ids.md, Minted
    #[must_use]
    pub fn check(&self) -> [u8; 2] {
        let (mut low, mut high) = (0u8, 0u8);
        for &byte in self.table.as_bytes().iter().chain(&self.bits) {
            low = low.wrapping_add(byte);
            high = high.wrapping_add(low);
        }
        [low, high]
    }

    /// docs/spec/storage/ids.md, Minted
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

    /// docs/spec/runtime/value.yaml, Encoded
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

    /// docs/spec/storage/ids.md, Minted
    #[must_use]
    pub fn text(&self) -> String {
        let mut text = String::with_capacity(self.table.len() + 1 + Self::DIGITS);
        self.push(&mut text);
        text
    }

    /// docs/spec/storage/ids.md, Minted
    pub fn push(&self, out: &mut String) {
        out.push_str(self.table);
        out.push('|');
        out.push_str(Hex::digits(&self.bits).as_flattened().as_str());
        out.push_str(Hex::digits(&self.check()).as_flattened().as_str());
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    #[must_use]
    pub const fn size(table: usize) -> usize {
        2 + table + 1 + Self::DIGITS
    }
}
