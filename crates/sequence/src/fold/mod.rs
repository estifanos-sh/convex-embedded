//! docs/spec/fields/merge.yaml, Fold

mod covers;
mod field;
mod handles;
mod keyed;
mod list;
mod mark;
mod positions;
mod reach;
mod row;
mod rows;
mod runs;
mod text;
mod touched;
mod view;

pub use field::Fold;
#[cfg(feature = "bench")]
pub use positions::Placed;
pub use row::{Base, Bases, Form, Frontier, Op, Reading, Row, Side};
pub use rows::PENDING;
#[cfg(feature = "bench")]
pub use text::Sown;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Work {
    pub compares: u64,
    pub steps: u64,
    pub passed: u64,
    pub walked: u64,
    pub undone: u64,
    pub redone: u64,
    pub replayed: u64,
    pub climbed: u64,
    pub sought: u64,
    pub corrected: u64,
    pub rendered: u64,
    pub excluded: u64,
    pub reheld: u64,
    pub reseated: u64,
    pub waited: u64,
}
