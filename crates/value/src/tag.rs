/// The byte each [`crate::Value`] variant is encoded behind, and the one NaN a float may hold, so
/// equal values have equal bytes. TypeScript's `Tag` (`lib/tag.ts`) declares the same.
pub struct Tag;

impl Tag {
    pub const NULL: u8 = 0;
    pub const INT64: u8 = 1;
    pub const FLOAT64: u8 = 2;
    pub const FALSE: u8 = 3;
    pub const TRUE: u8 = 4;
    pub const STRING: u8 = 5;
    pub const BYTES: u8 = 6;
    pub const ARRAY: u8 = 7;
    pub const OBJECT: u8 = 8;
    pub const COMMIT_TS: u8 = 9;
    /// A string of the shape [`crate::Minted`] reads, and every one: its table, then its bytes.
    pub const ID: u8 = 10;
    pub const NAN: u64 = 0x7ff8_0000_0000_0000;
}
