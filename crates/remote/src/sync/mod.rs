//! The Convex sync protocol without IO: the messages the driver sends and receives, their JSON
//! codec, and the client state machine that orders a session's query set, identity and
//! mutations.

mod client;
mod inbound;
#[cfg(feature = "counters")]
mod ledger;
mod logged;
mod outbound;
mod result;
mod value;
mod wire;

pub use client::{Answered, SyncClient};
pub use inbound::{ServerMessage, StateModification};
#[cfg(feature = "counters")]
pub use ledger::{CROSSINGS, Crossed, Crossings};
pub use logged::{Asked, Function, Heard, Logged, Named};
pub use outbound::{ClientMessage, Query, QuerySetModification};
pub use result::{FunctionResult, QueryResults, Returned, SubscriberId};
pub use value::{ConvexError, Value};
pub use wire::{
    AuthenticationToken, IdentityVersion, LogLinesMessage, QueryId, QuerySetVersion,
    SerializedArgs, SessionId, SessionRequestSeqNumber, StateVersion, Timestamp, UdfPath,
};
