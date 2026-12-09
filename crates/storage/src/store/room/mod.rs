//! The store's room order and what it holds (docs/spec/sync/peers.yaml, Room).

pub(crate) mod claims;
pub(crate) mod landing;
pub(crate) mod moves;
pub(crate) mod named;
mod order;
pub(crate) mod own;
pub(crate) mod presence;

pub use self::claims::Claims;
pub use self::landing::Unit;
pub use self::moves::{Motion, Moved, Moves};
pub use self::named::{Keyed, Named};
#[cfg(feature = "counters")]
pub use self::order::WORK;
pub use self::order::{
    CellKey, Change, Claimed, Composed, Effect, Epoch, Fact, Frame, Framed, Hold, Keep, Kept,
    LandedUnits, Placed, Projector, Proof, Pruned, Pushed, ROW, Render, Rendered, Room, RowKey,
    RowState, Shown, Sign, Snapshots, Stored, Taken, UnitKey, UnitLanded, Write,
};
pub use self::own::Record;
pub use self::presence::Presence;
#[cfg(feature = "counters")]
pub use self::presence::STOOD;
pub use crate::store::order::{Event, Facts, Order};
