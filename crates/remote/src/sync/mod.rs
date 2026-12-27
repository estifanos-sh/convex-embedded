//! docs/spec/sync/link.yaml, Driven, Chains

mod client;
mod decode;
mod encode;

pub use ::value::Value;
pub(crate) use client::Read;
pub use client::{
    Answered, Asked, Function, Heard, Logged, Named, QueryResults, SubscriberId, SyncClient,
};
pub(crate) use decode::TransitionChunkDecoder;
pub use decode::{
    ConvexError, FunctionResult, LogLinesMessage, Returned, ServerMessage, StateModification,
    StateVersion, Timestamp,
};
pub use encode::{
    AuthenticationToken, ClientMessage, Query, QuerySetModification, SerializedArgs, SessionId,
    UdfPath,
};

pub type QueryId = u32;
pub type QuerySetVersion = u32;
pub type IdentityVersion = u32;
pub type SessionRequestSeqNumber = u32;
