use hpke::{Deserializable as _, OpModeR, OpModeS, Serializable as _};
use value::Digest;
use zeroize::Zeroize as _;

use crate::entropy::Drawn;
use crate::key::KEY_ID;
use crate::layout::{Public, Wrap};
use crate::suite::{self, ENCAPSULATED, Suite, named};
use crate::{Entropy, Holder, Kdf, Kem, Key, Message, SealError, TAG, WrapAead};

/// docs/spec/sync/seal.yaml, Wrapped
const WRAPPED: &[u8] = b"convex-embedded/seal/wrapped\0";

fn info(root: &Digest, id: &[u8; KEY_ID], recipient: &[u8; 32]) -> Result<Message, SealError> {
    Message::new(WRAPPED, &mut |out| {
        out.raw(root);
        out.raw(id);
        out.raw(recipient);
    })
}

/// docs/spec/sync/seal.yaml, Verified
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

/// docs/spec/sync/seal.yaml, Verified
const fn small(first: u8, fill: u8, last: u8) -> [u8; 32] {
    let mut out = [fill; 32];
    out[0] = first;
    out[31] = last;
    out
}

/// docs/spec/sync/seal.yaml, Verified; docs/spec/sync/keys.yaml, Strict
pub(crate) fn wrappable(recipient: &[u8; 32]) -> bool {
    let mut masked = *recipient;
    masked[31] &= 0x7f;
    !SMALL.contains(&masked)
}

/// docs/spec/sync/seal.yaml, Wrapped; docs/spec/fields/sealed.yaml, Suited
pub fn wrap(
    entropy: &mut Entropy,
    root: &Digest,
    recipient: &Public,
    key: &Key,
) -> Result<Wrap, SealError> {
    let public = suite::public(recipient)?;
    let info = info(root, key.id(), &named(recipient))?;
    let mut sealed = vec![0; 32 + TAG];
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
        suite: recipient.suite,
        enc: enc.to_bytes().to_vec(),
        sealed,
    })
}

/// docs/spec/sync/seal.yaml, Wrapped; docs/spec/fields/sealed.yaml, Suited
pub fn unwrap(
    holder: &Holder,
    root: &Digest,
    id: &[u8; KEY_ID],
    wrap: &Wrap,
) -> Result<Key, SealError> {
    match Suite::decode(wrap.suite)? {
        Suite::Hybrid => {}
    }
    // docs/spec/fields/sealed.yaml, Matched
    if wrap.suite != holder.published().suite {
        return Err(SealError::malformed(
            "a wrap of another suite than its recipient's",
        ));
    }
    if wrap.enc.len() != ENCAPSULATED || wrap.sealed.len() != 32 + TAG {
        return Err(SealError::malformed("a wrap"));
    }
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
