//! The store's room order and what it holds (docs/spec/sync/peers.yaml, Room).

mod check;
pub(crate) mod claims;
pub(crate) mod landing;
pub(crate) mod moves;
pub(crate) mod named;
mod order;
pub(crate) mod own;
pub(crate) mod presence;
mod records;
mod render;

pub use self::check::{Proof, Taken};
pub use self::claims::Claims;
pub use self::landing::Unit;
pub use self::landing::{LandedUnits, UnitLanded};
pub use self::moves::{Motion, Moved, Moves};
pub use self::named::{Keyed, Named};
#[cfg(feature = "counters")]
pub use self::order::WORK;
pub use self::order::{
    CellKey, Composed, Effect, Epoch, Frame, Hold, Projector, Pruned, ROW, Room, RowKey, Sign,
    Snapshots, UnitKey, Write,
};
pub use self::own::Record;
pub use self::own::{Claimed, Pushed};
pub use self::presence::Presence;
#[cfg(feature = "counters")]
pub use self::presence::STOOD;
pub use self::records::{DELETED, Fact, Keep, Kept, PROVED, Place, Restored, Stored, digest};
pub use self::render::{
    Change, Framed, Placed, Render, Rendered, RowState, Shown, Tables, projected,
};
pub use crate::store::order::{Event, Facts, Order};
