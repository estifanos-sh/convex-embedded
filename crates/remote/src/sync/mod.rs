//! The Convex sync protocol without IO: the messages the driver sends and receives, their JSON
//! codec, and the client state machine that orders a session's query set, identity and
//! mutations.

mod client;
mod inbound;
mod outbound;
mod result;
mod value;
mod wire;

pub use client::SyncClient;
pub use inbound::{ServerMessage, StateModification};
pub use outbound::{ClientMessage, Query, QuerySetModification};
pub use result::{FunctionResult, QueryResults, SubscriberId};
pub use value::{decode, json, ConvexError, Value};
pub use wire::{
    AuthenticationToken, IdentityVersion, LogLinesMessage, QueryId, QuerySetVersion,
    SerializedArgs, SessionId, SessionRequestSeqNumber, StateVersion, Timestamp, UdfPath,
};
