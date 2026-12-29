//! docs/spec/sync/seal.yaml, Devices, Wrapped, Enveloped, Drawn; docs/spec/fields/sealed.yaml, Frozen, Layouts; docs/spec/sync/keys.yaml, Keyring

mod audience;
mod code;
#[cfg(feature = "component")]
pub mod component;
mod entropy;
mod envelope;
mod error;
mod file;
mod invite;
mod key;
pub mod layout;
mod log;
mod message;
mod request;
mod seed;
mod staging;
mod suite;
mod text;
mod wrap;

pub use audience::{Audience, Item, Moves, Now, Refusal, Row, Succession, pages};
pub use code::{CODE, Code, Pin, joined, label, labelable, unjoined, unlabel};
pub use entropy::Entropy;
pub use envelope::{
    Bound, HANDLE, NONCE, OVERHEAD, TAG, Under, generation, link, sealed_under, unlink,
};
pub use error::SealError;
pub use file::Stream;
pub use invite::{INVITE, Invitation, proves};
pub use key::{Device, Holder, KEY_ID, Key};
pub use log::{Chain, Coded, Held, History, Joined, Labeled, Log, Logs, carries};
use message::Message;
pub use request::Request;
pub use seed::{Seed, roomed_by, said_by};
pub use staging::{Claim, Prior, Replayed, Stage};
pub use suite::{ENCAPSULATED, PUBLIC, Suite, named, read};
pub use text::Fingerprint;
pub use wrap::{unwrap, wrap};

/// docs/spec/sync/seal.yaml, Wrapped; docs/spec/fields/sealed.yaml, Suited
type Kem = hpke::kem::XWing;
type Kdf = hpke::kdf::HkdfSha256;
type WrapAead = hpke::aead::ChaCha20Poly1305;
