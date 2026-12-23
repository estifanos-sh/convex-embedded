//! docs/spec/sync/peers.yaml, Room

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
pub use self::moves::Motion;
pub use self::named::{Keyed, Named};
#[cfg(feature = "counters")]
pub use self::order::WORK;
pub use self::order::{
    Audience, CellKey, Composed, Effect, Epoch, Frame, Hold, Projector, Pruned, ROW, Room, RowKey,
    Sign, Snapshots, UnitKey, Write,
};
pub use self::own::{Claimed, Pushed};
pub use self::own::{Ours, Record};
pub use self::presence::Presence;
#[cfg(feature = "counters")]
pub use self::presence::{JUDGED, STOOD};
pub use self::records::{
    DELETED, Fact, Keep, Kept, PROVED, Place, Restored, Stored, Unswitched, Verdict, digest,
};
#[cfg(feature = "counters")]
pub(crate) use self::records::{framed, proved};
pub use self::render::{
    Change, Covers, Framed, Placed, Render, Rendered, RowState, Shown, Switched, Tables, Whose,
    projected,
};
pub use crate::store::order::{Event, Facts, Order, Rowed};
