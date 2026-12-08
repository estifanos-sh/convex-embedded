use aes_gcm_siv::AeadInOut as _;
use hkdf::Hkdf;
use sha2::Sha256;
use value::{Digest, Reader, Writer};
use zeroize::Zeroize as _;

use crate::envelope::padded;
use crate::layout::{Body, Entry, Kind, Op};
use crate::message::LONGEST;
use crate::{Device, Entropy, Key, Message, NONCE, SealError, TAG};

/// A code's width: 128 bits, the one factor a code is (docs/spec/sync/keys.yaml, Codes).
pub const CODE: usize = 16;

/// The labels a code's member seed is expanded under, so one code derives a link member and a
/// recovery member that share nothing, and its text says nothing of its kind.
const LINK: &[u8] = b"convex-embedded/seal/link-code\0";
const RECOVERY: &[u8] = b"convex-embedded/seal/recovery-code\0";
/// What a `Linked` entry's sealed code and a `Labeled` entry's sealed label are bound under.
const CODED: &[u8] = b"convex-embedded/seal/coded\0";
const LABELED: &[u8] = b"convex-embedded/seal/labeled\0";

/// A link or recovery code, wiped as it drops (docs/spec/sync/keys.yaml, Codes); a clone is wiped
/// as it drops too, so a holder clones one rather than copying its bytes out.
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

    /// The member this code derives in the account rooted at `root`: the Ed25519 seed HKDF-SHA256
    /// expands from it, salted by the root, under `kind`'s label, so a code derives a member of
    /// one account alone.
    ///
    /// # Errors
    /// A kind no code derives.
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

    /// This code sealed for a `Linked` entry naming `key`, its link member, under `generation`,
    /// the account's generation newest at the entry's place: the drawn nonce and the code with
    /// its tag.
    ///
    /// # Errors
    /// None in practice.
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

    /// The code a `Linked` entry seals, shown only once it opens under `generation` and derives
    /// the link member `key` the entry names.
    ///
    /// # Errors
    /// A code that does not open, or derives another member.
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

/// `text`, a device's label of itself, sealed for the `Labeled` entry `signer` signs under
/// `generation`, the account's generation newest at its place: a codec string, Padmé-padded
/// (docs/spec/fields/sealed.yaml, Padded); the drawn nonce, and the padded string with its tag.
///
/// # Errors
/// None in practice: a label past the bound a signed entry holds is refused as it is signed.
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

/// Whether the `Labeled` entry sealing `text` fits the bound a signed entry holds, so a host's
/// label past it is refused typed before any append (docs/spec/sync/keys.yaml, Labeled).
#[must_use]
pub fn labelable(text: &str) -> bool {
    let mut plain = Writer::measure();
    plain.str(text);
    let sealed = padded(plain.size()) + TAG;
    sealed <= LONGEST
        && Entry {
            body: Body {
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

/// The label a `Labeled` entry `signer` signed seals under `generation`: one opened under
/// another signer, root or generation does not authenticate.
///
/// # Errors
/// A label that does not open, or whose plaintext is not a codec string.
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
