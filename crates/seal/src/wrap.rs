use hpke::{Deserializable as _, OpModeR, OpModeS, Serializable as _};
use value::Digest;
use zeroize::Zeroize as _;

use crate::entropy::Drawn;
use crate::key::KEY_ID;
use crate::layout::Wrap;
use crate::{Entropy, Holder, Kdf, Kem, Key, Message, SealError, WrapAead};

/// What a wrap's HPKE info binds: its keyring's root, the key's id and the recipient, so a wrap
/// moved to another keyring, key or member does not open.
const WRAPPED: &[u8] = b"convex-embedded/seal/wrapped\0";

fn info(root: &Digest, id: &[u8; KEY_ID], recipient: &[u8; 32]) -> Result<Message, SealError> {
    Message::new(WRAPPED, &mut |out| {
        out.raw(root);
        out.raw(id);
        out.raw(recipient);
    })
}

/// The X25519 public keys of small order, the top bit aside as RFC 7748 masks it, as libsodium's
/// `has_small_order` lists them: an agreement with each is all zero, which HPKE refuses to wrap to.
const SMALL: [[u8; 32]; 7] = [
    [0x00; 32],
    small(0x01, 0x00, 0x00),
    [
        0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f, 0xc4,
        0x6a, 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16, 0x5f, 0x49,
        0xb8, 0x00,
    ],
    [
        0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83, 0xef,
        0x5b, 0x04, 0x44, 0x5c, 0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd, 0xd0, 0x9f,
        0x11, 0x57,
    ],
    small(0xec, 0xff, 0x7f),
    small(0xed, 0xff, 0x7f),
    small(0xee, 0xff, 0x7f),
];

/// A key of `first`, then `fill`, then `last`.
const fn small(first: u8, fill: u8, last: u8) -> [u8; 32] {
    let mut out = [fill; 32];
    out[0] = first;
    out[31] = last;
    out
}

/// Whether a wrap reaches `recipient`: an X25519 key not of small order
/// (docs/spec/sync/keys.yaml, Strict).
pub(crate) fn wrappable(recipient: &[u8; 32]) -> bool {
    let mut masked = *recipient;
    masked[31] &= 0x7f;
    !SMALL.contains(&masked)
}

/// Wraps `key` of the keyring `root` to the X25519 `recipient`: HPKE base mode (RFC 9180), single
/// shot, its ephemeral key drawn from the sealing stream.
///
/// # Errors
/// A recipient that is not a key.
pub fn wrap(
    entropy: &mut Entropy,
    root: &Digest,
    recipient: &[u8; 32],
    key: &Key,
) -> Result<Wrap, SealError> {
    let public = <Kem as hpke::Kem>::PublicKey::from_bytes(recipient)
        .map_err(|_| SealError::malformed("a recipient"))?;
    let info = info(root, key.id(), recipient)?;
    let mut sealed = [0; 48];
    sealed[..32].copy_from_slice(key.secret());
    let (enc, tag) = hpke::single_shot_seal_inout_detached_with_rng::<WrapAead, Kdf, Kem>(
        &OpModeS::Base,
        &public,
        info.bytes(),
        (&mut sealed[..32]).into(),
        &[],
        &mut Drawn(entropy),
    )
    .map_err(|_| {
        sealed.zeroize();
        SealError::malformed("a recipient")
    })?;
    sealed[32..].copy_from_slice(&tag.to_bytes());
    Ok(Wrap {
        enc: enc
            .to_bytes()
            .as_slice()
            .try_into()
            .map_err(|_| SealError::malformed("an encapsulated key"))?,
        sealed,
    })
}

/// Opens a wrap with the recipient's secret, and checks the key against the id the log names.
///
/// # Errors
/// A wrap that does not open, or whose key is not the named one.
pub fn unwrap(
    holder: &Holder,
    root: &Digest,
    id: &[u8; KEY_ID],
    wrap: &Wrap,
) -> Result<Key, SealError> {
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(&wrap.enc)
        .map_err(|_| SealError::malformed("an encapsulated key"))?;
    let tag = hpke::aead::AeadTag::<WrapAead>::from_bytes(&wrap.sealed[32..])
        .map_err(|_| SealError::malformed("a wrap's tag"))?;
    let info = info(root, id, holder.public())?;
    let mut secret = [0; 32];
    secret.copy_from_slice(&wrap.sealed[..32]);
    hpke::single_shot_open_inout_detached::<WrapAead, Kdf, Kem>(
        &OpModeR::Base,
        holder.private(),
        &enc,
        info.bytes(),
        (&mut secret[..]).into(),
        &[],
        &tag,
    )
    .map_err(|_| SealError::forged("a wrap"))?;
    let key = Key::new(secret);
    secret.zeroize();
    let key = key?;
    if key.id() == id {
        Ok(key)
    } else {
        Err(SealError::forged("a wrapped key's id"))
    }
}
