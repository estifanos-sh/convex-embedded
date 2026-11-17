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
