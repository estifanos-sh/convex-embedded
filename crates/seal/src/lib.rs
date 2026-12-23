//! docs/spec/sync/seal.yaml, Devices, Wrapped, Enveloped, Drawn; docs/spec/fields/sealed.yaml, Frozen, Layouts; docs/spec/sync/keys.yaml, Keyring

mod code;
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
mod suite;
mod text;
mod wrap;

pub use code::{CODE, Code, Pin, joined, label, labelable, unjoined, unlabel};
pub use entropy::Entropy;
pub use envelope::{
    Bound, HANDLE, NONCE, OVERHEAD, Place, TAG, Under, generation, link, sealed_under, unlink,
};
pub use error::SealError;
pub use file::Stream;
pub use invite::{INVITE, Invitation, proves};
pub use key::{Device, Holder, KEY_ID, Key};
pub use log::{Coded, Held, Joined, Labeled, Log, Recipient, Succession, carries, committed};
use message::Message;
pub use request::Request;
pub use seed::{Seed, roomed_by, said_by};
pub use suite::{ENCAPSULATED, PUBLIC, Suite, named, read};
pub use text::Fingerprint;
pub use wrap::{unwrap, wrap};

/// docs/spec/sync/seal.yaml, Wrapped; docs/spec/fields/sealed.yaml, Suited
type Kem = hpke::kem::XWing;
type Kdf = hpke::kdf::HkdfSha256;
type WrapAead = hpke::aead::ChaCha20Poly1305;

/// docs/spec/sync/seal.yaml, Wrapped
pub const WRAPPED: usize = 1 + 2 + ENCAPSULATED + 1 + 32 + TAG;
