//! End-to-end sealing on the device: a device's keys from its replica's Ed25519 seed; keyrings,
//! each a signed hash-chain log of members and generations of an X25519 key; HPKE wraps (RFC
//! 9180) of a generation to each member; sender records, each a sender key a writer drew wrapped
//! to a generation, naming the writer, and signed; and sealed values and log rows, AES-256-GCM-SIV
//! envelopes of Padmé-padded plaintexts (docs/spec/fields/sealed.yaml; docs/spec/sync/keys.yaml).
//!
//! Every key, nonce and HPKE ephemeral comes from the ratcheted sealing stream ([`Entropy`]); no
//! call reads the OS. Every layout is generated (`layout`, from
//! `packages/embedded/src/contract/seal.ts`) and frozen.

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
mod text;
mod wrap;

pub use code::{CODE, Code, label, labelable, unlabel};
pub use entropy::Entropy;
pub use envelope::{
    Bound, HANDLE, NONCE, OVERHEAD, Place, TAG, VERSION, generation, link, sealed_under, unlink,
};
pub use error::SealError;
pub use file::Stream;
pub use invite::{INVITE, Invitation, proves};
pub use key::{Device, Holder, KEY_ID, Key, agreement};
pub use log::{Coded, Held, Labeled, Log, Recipient, Succession, committed};
use message::Message;
pub use request::Request;
pub use seed::{Seed, framed_by, leased_by, roomed_by, said_by};
pub use text::Fingerprint;
pub use wrap::{unwrap, wrap};

type Kem = hpke::kem::X25519HkdfSha256;
type Kdf = hpke::kdf::HkdfSha256;
type WrapAead = hpke::aead::ChaCha20Poly1305;

/// HPKE's encapsulated key and the sealed 32-byte key with its tag: a wrap's bytes.
pub const WRAPPED: usize = 32 + 32 + TAG;
