//! Protocol v19 (`arch/protocol.md`) prototyped for text fields, the device half: identities
//! (§2.1), records and canonical entries (§3), the visible digest (§2.5), and the device engine
//! (§4.1) over the store's LSM engine and the walker. `packages/embedded/src/sequence/proto` is
//! the deployment half, held to the same bytes.

mod copy;
mod device;
mod diff;
mod id;
mod op;
mod pages;
mod visible;

pub use device::{Device, Error, State};
pub use diff::Diff;
pub use id::{Hash, Scalar, Writer, SCALAR, WRITER};
pub use op::{Change, Entry, Op, Record};
pub use pages::{leaves, Builder, Child, Id, Items, Load, Page, Tree};
pub use visible::{Digest, Run, Runs};
