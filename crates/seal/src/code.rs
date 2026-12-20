use aes_gcm_siv::AeadInOut as _;
use hkdf::Hkdf;
use sha2::Sha256;
use value::{Digest, Reader, Writer};
use zeroize::Zeroize as _;

use crate::envelope::padded;
use crate::layout::{Body, Entry, Kind, Op};
use crate::message::LONGEST;
use crate::suite::Suite;
use crate::{Device, Entropy, Key, Message, NONCE, SealError, TAG};

/// docs/spec/sync/keys.yaml, Codes
pub const CODE: usize = 16;

/// docs/spec/sync/seal.yaml, Domains; docs/spec/sync/keys.yaml, Codes
const LINK: &[u8] = b"convex-embedded/seal/link-code\0";
const RECOVERY: &[u8] = b"convex-embedded/seal/recovery-code\0";
/// docs/spec/sync/seal.yaml, Domains, Generational
const CODED: &[u8] = b"convex-embedded/seal/coded\0";
const LABELED: &[u8] = b"convex-embedded/seal/labeled\0";
const JOINED: &[u8] = b"convex-embedded/seal/joined\0";

/// docs/spec/sync/seal.yaml, Wiped; docs/spec/sync/keys.yaml, Codes
#[derive(Clone)]
pub struct Code([u8; CODE]);

impl Code {
    #[must_use]
    pub fn fresh(entropy: &mut Entropy) -> Self {
        Self(entropy.bytes())
    }

    #[must_use]
    pub const fn new(bytes: [u8; CODE]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8; CODE] {
        &self.0
    }

    /// docs/spec/sync/keys.yaml, Codes
    pub fn member(&self, root: &Digest, kind: Kind) -> Result<Device, SealError> {
        let label = match kind {
            Kind::Link => LINK,
            Kind::Recovery => RECOVERY,
            Kind::Device | Kind::Account | Kind::Sealer => {
                return Err(SealError::malformed("a code of a kind no code derives"));
            }
        };
        let mut seed = [0; 32];
        Hkdf::<Sha256>::new(Some(root), &self.0)
            .expand(label, &mut seed)
            .map_err(|_| SealError::malformed("a code's member"))?;
        let device = Device::new(&seed);
        seed.zeroize();
        device
    }

    /// docs/spec/sync/seal.yaml, Generational
    pub fn seal(
        &self,
        entropy: &mut Entropy,
        root: &Digest,
        generation: &Key,
        key: &[u8; 32],
    ) -> Result<([u8; NONCE], [u8; CODE + TAG]), SealError> {
        let nonce: [u8; NONCE] = entropy.bytes();
        let aad = coded(root, generation, key)?;
        let mut sealed = [0; CODE + TAG];
        sealed[..CODE].copy_from_slice(&self.0);
        let tag = generation
            .aead()?
            .encrypt_inout_detached(&nonce.into(), aad.bytes(), (&mut sealed[..CODE]).into())
            .map_err(|_| SealError::malformed("a sealed code"))?;
        sealed[CODE..].copy_from_slice(&tag);
        Ok((nonce, sealed))
    }

    /// docs/spec/sync/seal.yaml, Generational
    pub fn open(
        root: &Digest,
        generation: &Key,
        key: &[u8; 32],
        nonce: &[u8; NONCE],
        sealed: &[u8; CODE + TAG],
    ) -> Result<Self, SealError> {
        let aad = coded(root, generation, key)?;
        let mut code = [0; CODE];
        code.copy_from_slice(&sealed[..CODE]);
        let tag: [u8; TAG] = sealed[CODE..]
            .try_into()
            .map_err(|_| SealError::malformed("a sealed code's tag"))?;
        if generation
            .aead()?
            .decrypt_inout_detached(
                &(*nonce).into(),
                aad.bytes(),
                (&mut code[..]).into(),
                &tag.into(),
            )
            .is_err()
        {
            code.zeroize();
            return Err(SealError::forged("a sealed code"));
        }
        let code = Self(code);
        if code.member(root, Kind::Link)?.key() == *key {
            Ok(code)
        } else {
            Err(SealError::forged("a code deriving another link member"))
        }
    }
}

impl Drop for Code {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// docs/spec/sync/seal.yaml, Generational; docs/spec/fields/sealed.yaml, Padded
pub fn label(
    entropy: &mut Entropy,
    root: &Digest,
    generation: &Key,
    signer: &[u8; 32],
    text: &str,
) -> Result<([u8; NONCE], Vec<u8>), SealError> {
    let nonce: [u8; NONCE] = entropy.bytes();
    let aad = labeled(root, generation, signer)?;
    let mut plain = Writer::new();
    plain.str(text);
    let mut sealed = plain.finish();
    sealed.resize(padded(sealed.len()), 0);
    let tag = generation
        .aead()?
        .encrypt_inout_detached(&nonce.into(), aad.bytes(), (&mut sealed[..]).into())
        .map_err(|_| SealError::malformed("a sealed label"))?;
    sealed.extend_from_slice(&tag);
    Ok((nonce, sealed))
}

/// docs/spec/sync/seal.yaml, Generational; docs/spec/sync/keys.yaml, Labeled
#[must_use]
pub fn labelable(text: &str) -> bool {
    let mut plain = Writer::measure();
    plain.str(text);
    let sealed = padded(plain.size()) + TAG;
    sealed <= LONGEST
        && Entry {
            body: Body {
                suite: Suite::NEWEST.number(),
                prev: [0; 32],
                signer: [0; 32],
                anchor: None,
                op: Op::Labeled {
                    nonce: [0; NONCE],
                    sealed: vec![0; sealed],
                },
                from: None,
            },
            signature: [0; 64],
        }
        .size()
            <= LONGEST
}

/// docs/spec/sync/seal.yaml, Generational
pub fn unlabel(
    root: &Digest,
    generation: &Key,
    signer: &[u8; 32],
    nonce: &[u8; NONCE],
    sealed: &[u8],
) -> Result<String, SealError> {
    let aad = labeled(root, generation, signer)?;
    let (body, tag) = sealed
        .split_at_checked(sealed.len().saturating_sub(TAG))
        .filter(|(_, tag)| tag.len() == TAG)
        .ok_or_else(|| SealError::malformed("a sealed label's tag"))?;
    let tag: [u8; TAG] = tag
        .try_into()
        .map_err(|_| SealError::malformed("a sealed label's tag"))?;
    let mut plain = body.to_vec();
    if generation
        .aead()?
        .decrypt_inout_detached(
            &(*nonce).into(),
            aad.bytes(),
            (&mut plain[..]).into(),
            &tag.into(),
        )
        .is_err()
    {
        return Err(SealError::forged("a sealed label"));
    }
    Reader::new(&plain).str().map_err(SealError::layout)
}

/// docs/spec/sync/seal.yaml, Generational; docs/spec/sync/keys.yaml, Trusted
pub fn joined(
    entropy: &mut Entropy,
    root: &Digest,
    generation: &Key,
    signer: &[u8; 32],
    pin: &Pin,
) -> Result<Op, SealError> {
    let nonce: [u8; NONCE] = entropy.bytes();
    let aad = joining(root, generation, signer)?;
    let mut sealed = [0; 112];
    let (body, tail) = sealed.split_at_mut(96);
    for (chunk, part) in
        body.as_chunks_mut::<32>()
            .0
            .iter_mut()
            .zip([pin.room, pin.invite, pin.inviter])
    {
        *chunk = part;
    }
    let tag = generation
        .aead()?
        .encrypt_inout_detached(&nonce.into(), aad.bytes(), body.into())
        .map_err(|_| SealError::malformed("a sealed join"))?;
    tail.copy_from_slice(&tag);
    Ok(Op::Joined { nonce, sealed })
}

/// docs/spec/sync/keys.yaml, Trusted
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    pub room: Digest,
    pub invite: Digest,
    pub inviter: Digest,
}

/// docs/spec/sync/seal.yaml, Generational; docs/spec/sync/keys.yaml, Trusted
pub fn unjoined(
    root: &Digest,
    generation: &Key,
    signer: &[u8; 32],
    (nonce, sealed): (&[u8; NONCE], &[u8; 112]),
) -> Result<Pin, SealError> {
    let aad = joining(root, generation, signer)?;
    let mut plain = *sealed;
    let (body, tag) = plain.split_at_mut(96);
    let tag: [u8; TAG] = (&*tag)
        .try_into()
        .map_err(|_| SealError::malformed("a sealed join's tag"))?;
    let opened = generation.aead()?.decrypt_inout_detached(
        &(*nonce).into(),
        aad.bytes(),
        (&mut *body).into(),
        &tag.into(),
    );
    let pin = match body.as_chunks::<32>().0 {
        [audience, digest, by] => Some(Pin {
            room: *audience,
            invite: *digest,
            inviter: *by,
        }),
        _ => None,
    };
    plain.zeroize();
    match (opened, pin) {
        (Ok(()), Some(pin)) => Ok(pin),
        _ => Err(SealError::forged("a sealed join")),
    }
}

fn coded(root: &Digest, generation: &Key, key: &[u8; 32]) -> Result<Message, SealError> {
    Message::new(CODED, &mut |out| {
        out.raw(root);
        out.raw(generation.id());
        out.raw(key);
    })
}

fn labeled(root: &Digest, generation: &Key, signer: &[u8; 32]) -> Result<Message, SealError> {
    Message::new(LABELED, &mut |out| {
        out.raw(root);
        out.raw(generation.id());
        out.raw(signer);
    })
}

fn joining(root: &Digest, generation: &Key, signer: &[u8; 32]) -> Result<Message, SealError> {
    Message::new(JOINED, &mut |out| {
        out.raw(root);
        out.raw(generation.id());
        out.raw(signer);
    })
}
