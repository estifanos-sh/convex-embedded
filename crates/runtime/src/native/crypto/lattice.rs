//! docs/spec/runtime/engine.yaml, Crypto

use der::asn1::OctetStringRef;
use der::{AnyRef, Decode, Tag, TagNumber, Tagged};
#[expect(
    deprecated,
    reason = "docs/spec/runtime/engine.yaml, Crypto"
)]
use ml_kem::ExpandedKeyEncoding;
use ml_kem::{Decapsulate, Encapsulate, KeyExport};
use p256::NistP256;
use p384::NistP384;
use sha3::{Digest, Sha3_256};
use shake::{ExtendableOutput, Shake256, Update, XofReader};

use super::curve::{scalar, shared};
use super::document::{self, Parameters};
use super::{Entropy, failed, record};
use crate::native::{Call, Fault};
use crate::sys::JSValue;

/// docs/spec/runtime/engine.yaml, Crypto
const MAX_CONTEXT: usize = 255;

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
enum Dsa {
    L44,
    L65,
    L87,
}

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
enum Kem {
    K512,
    K768,
    K1024,
}

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
enum Hybrid {
    P256,
    X25519,
    P384,
}

/// docs/spec/runtime/engine.yaml, Crypto
#[derive(Clone, Copy)]
enum Lattice {
    Dsa(Dsa),
    Kem(Kem),
    Hybrid(Hybrid),
}

macro_rules! by_dsa {
    ($set:expr, $P:ident => $body:expr) => {
        match $set {
            Dsa::L44 => {
                type $P = ml_dsa::MlDsa44;
                $body
            }
            Dsa::L65 => {
                type $P = ml_dsa::MlDsa65;
                $body
            }
            Dsa::L87 => {
                type $P = ml_dsa::MlDsa87;
                $body
            }
        }
    };
}

macro_rules! by_kem {
    ($set:expr, $P:ident => $body:expr) => {
        match $set {
            Kem::K512 => {
                type $P = ml_kem::MlKem512;
                $body
            }
            Kem::K768 => {
                type $P = ml_kem::MlKem768;
                $body
            }
            Kem::K1024 => {
                type $P = ml_kem::MlKem1024;
                $body
            }
        }
    };
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn data(message: &str) -> Fault {
    failed("DataError", message)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn operation(message: &str) -> Fault {
    failed("OperationError", message)
}

fn exact<const N: usize>(bytes: &[u8], message: &str) -> Result<[u8; N], Fault> {
    <[u8; N]>::try_from(bytes).map_err(|_| data(message))
}

impl Dsa {
    fn arcs(self) -> &'static [u8] {
        match self {
            Self::L44 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x11],
            Self::L65 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x12],
            Self::L87 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x13],
        }
    }

    fn public_len(self) -> usize {
        match self {
            Self::L44 => 1312,
            Self::L65 => 1952,
            Self::L87 => 2592,
        }
    }

    fn expanded_len(self) -> usize {
        match self {
            Self::L44 => 2560,
            Self::L65 => 4032,
            Self::L87 => 4896,
        }
    }

    fn public(self, seed: &[u8; 32]) -> Vec<u8> {
        let seed = ml_dsa::Seed::from(*seed);
        by_dsa!(self, P => ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed).verifying_key().encode().to_vec())
    }

    fn expanded(self, seed: &[u8; 32]) -> Vec<u8> {
        let seed = ml_dsa::Seed::from(*seed);
        by_dsa!(self, P => {
            #[expect(
                deprecated,
                reason = "docs/spec/runtime/engine.yaml, Crypto"
            )]
            let expanded = ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed).to_expanded();
            expanded.to_vec()
        })
    }

    fn sign(
        self,
        seed: &[u8; 32],
        context: &[u8],
        data: &[u8],
        entropy: &Entropy,
    ) -> Option<Vec<u8>> {
        let seed = ml_dsa::Seed::from(*seed);
        by_dsa!(self, P => ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed)
            .sign_randomized(data, context, &mut entropy.rng())
            .ok()
            .map(|signature| signature.encode().to_vec()))
    }

    fn verify(self, public: &[u8], context: &[u8], data: &[u8], signature: &[u8]) -> bool {
        by_dsa!(self, P => {
            let key = ml_dsa::EncodedVerifyingKey::<P>::try_from(public)
                .ok()
                .map(|key| ml_dsa::VerifyingKey::<P>::decode(&key));
            let signature = ml_dsa::EncodedSignature::<P>::try_from(signature)
                .ok()
                .and_then(|signature| ml_dsa::Signature::<P>::decode(&signature));
            key.zip(signature)
                .is_some_and(|(key, signature)| key.verify_with_context(data, context, &signature))
        })
    }
}

impl Kem {
    fn arcs(self) -> &'static [u8] {
        match self {
            Self::K512 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04, 0x01],
            Self::K768 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04, 0x02],
            Self::K1024 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04, 0x03],
        }
    }

    fn public_len(self) -> usize {
        match self {
            Self::K512 => 800,
            Self::K768 => 1184,
            Self::K1024 => 1568,
        }
    }

    fn ciphertext_len(self) -> usize {
        match self {
            Self::K512 => 768,
            Self::K768 => 1088,
            Self::K1024 => 1568,
        }
    }

    fn public(self, seed: &[u8; 64]) -> Vec<u8> {
        let seed = ml_kem::Seed::from(*seed);
        by_kem!(self, P => ml_kem::DecapsulationKey::<P>::from_seed(seed)
            .encapsulation_key()
            .to_bytes()
            .to_vec())
    }

    fn expanded(self, seed: &[u8; 64]) -> Vec<u8> {
        let seed = ml_kem::Seed::from(*seed);
        by_kem!(self, P => {
            #[expect(
                deprecated,
                reason = "docs/spec/runtime/engine.yaml, Crypto"
            )]
            let expanded = ml_kem::DecapsulationKey::<P>::from_seed(seed).to_expanded_bytes();
            expanded.to_vec()
        })
    }

    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn encapsulate(self, public: &[u8], entropy: &Entropy) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        let invalid = || operation("ML-KEM encapsulation key is invalid");
        by_kem!(self, P => {
            let key = ml_kem::Key::<ml_kem::EncapsulationKey<P>>::try_from(public)
                .map_err(|_| invalid())?;
            let key = ml_kem::EncapsulationKey::<P>::new(&key).map_err(|_| invalid())?;
            let (ciphertext, shared) = key.encapsulate_with_rng(&mut entropy.rng());
            Ok((ciphertext.to_vec(), shared.to_vec()))
        })
    }

    fn decapsulate(self, seed: &[u8; 64], ciphertext: &[u8]) -> Result<Vec<u8>, Fault> {
        let seed = ml_kem::Seed::from(*seed);
        by_kem!(self, P => {
            let ciphertext = ml_kem::Ciphertext::<P>::try_from(ciphertext)
                .map_err(|_| operation("ML-KEM ciphertext has the wrong length"))?;
            let key = ml_kem::DecapsulationKey::<P>::from_seed(seed);
            Ok(key.decapsulate(&ciphertext).to_vec())
        })
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Derived {
    kem: [u8; 64],
    scalar: Vec<u8>,
    public: Vec<u8>,
}

impl Hybrid {
    fn kem(self) -> Kem {
        match self {
            Self::P256 | Self::X25519 => Kem::K768,
            Self::P384 => Kem::K1024,
        }
    }

    fn label(self) -> &'static [u8] {
        match self {
            Self::P256 => b"MLKEM768-P256",
            Self::X25519 => br"\.//^\",
            Self::P384 => b"MLKEM1024-P384",
        }
    }

    fn seed_len(self) -> usize {
        match self {
            Self::P256 => 128,
            Self::X25519 => 32,
            Self::P384 => 48,
        }
    }

    fn element_len(self) -> usize {
        match self {
            Self::P256 => 65,
            Self::X25519 => 32,
            Self::P384 => 97,
        }
    }

    fn public_len(self) -> usize {
        self.kem().public_len() + self.element_len()
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn scalar(self, seed: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        let found =
            match self {
                Self::P256 => seed.as_chunks::<32>().0.iter().find_map(|chunk| {
                    scalar::<NistP256>(chunk).map(|(_, point)| (&chunk[..], point))
                }),
                Self::P384 => seed.as_chunks::<48>().0.iter().find_map(|chunk| {
                    scalar::<NistP384>(chunk).map(|(_, point)| (&chunk[..], point))
                }),
                Self::X25519 => <[u8; 32]>::try_from(seed).ok().map(|secret| {
                    let public =
                        x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(secret));
                    (seed, public.as_bytes().to_vec())
                }),
            };
        found
            .map(|(secret, point)| (secret.to_vec(), point))
            .ok_or_else(|| operation("seed does not contain an elliptic curve private key"))
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn shared(self, secret: &[u8], element: &[u8]) -> Result<Vec<u8>, Fault> {
        let invalid = || operation("invalid elliptic curve point");
        match self {
            Self::X25519 => {
                let secret = <[u8; 32]>::try_from(secret).map_err(|_| invalid())?;
                let element = <[u8; 32]>::try_from(element).map_err(|_| invalid())?;
                let shared = x25519_dalek::StaticSecret::from(secret)
                    .diffie_hellman(&x25519_dalek::PublicKey::from(element));
                Ok(shared.as_bytes().to_vec())
            }
            Self::P256 | Self::P384 if element.first() != Some(&0x04) => Err(invalid()),
            Self::P256 => shared::<NistP256>(secret, element).ok_or_else(invalid),
            Self::P384 => shared::<NistP384>(secret, element).ok_or_else(invalid),
        }
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn derive(self, seed: &[u8; 32]) -> Result<Derived, Fault> {
        let mut full = vec![0u8; 64 + self.seed_len()];
        let mut shake = Shake256::default();
        shake.update(seed);
        shake.finalize_xof().read(&mut full);
        let (kem, group) = full.split_at(64);
        let kem =
            <[u8; 64]>::try_from(kem).map_err(|_| operation("hybrid KEM operation failed"))?;
        let (scalar, element) = self.scalar(group)?;
        let public = [self.kem().public(&kem), element].concat();
        Ok(Derived {
            kem,
            scalar,
            public,
        })
    }

    fn combine(self, kem: &[u8], group: &[u8], ciphertext: &[u8], element: &[u8]) -> Vec<u8> {
        Sha3_256::new()
            .chain_update(kem)
            .chain_update(group)
            .chain_update(ciphertext)
            .chain_update(element)
            .chain_update(self.label())
            .finalize()
            .to_vec()
    }

    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn encapsulate(
        self,
        public: &[u8],
        entropy: &mut Entropy,
    ) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        let (public, element) = public.split_at(self.kem().public_len());
        let (mut ciphertext, kem) = self.kem().encapsulate(public, entropy)?;
        let mut seed = vec![0u8; self.seed_len()];
        entropy.fill(&mut seed)?;
        let (ephemeral, sent) = self.scalar(&seed)?;
        let group = self.shared(&ephemeral, element)?;
        let shared = self.combine(&kem, &group, &sent, element);
        ciphertext.extend_from_slice(&sent);
        Ok((ciphertext, shared))
    }

    fn decapsulate(self, seed: &[u8; 32], ciphertext: &[u8]) -> Result<Vec<u8>, Fault> {
        let derived = self.derive(seed)?;
        let kem_len = self.kem().ciphertext_len();
        if ciphertext.len() != kem_len + self.element_len() {
            return Err(operation("hybrid KEM ciphertext has the wrong length"));
        }
        let (kem_ciphertext, sent) = ciphertext.split_at(kem_len);
        let kem = self.kem().decapsulate(&derived.kem, kem_ciphertext)?;
        let group = self.shared(&derived.scalar, sent)?;
        let element = &derived.public[self.kem().public_len()..];
        Ok(self.combine(&kem, &group, sent, element))
    }
}

impl Lattice {
    fn decode(call: &Call<'_>, at: usize) -> Result<Self, Fault> {
        match call.text(at)?.str() {
            "ML-DSA-44" => Ok(Self::Dsa(Dsa::L44)),
            "ML-DSA-65" => Ok(Self::Dsa(Dsa::L65)),
            "ML-DSA-87" => Ok(Self::Dsa(Dsa::L87)),
            "ML-KEM-512" => Ok(Self::Kem(Kem::K512)),
            "ML-KEM-768" => Ok(Self::Kem(Kem::K768)),
            "ML-KEM-1024" => Ok(Self::Kem(Kem::K1024)),
            "MLKEM768-P256" => Ok(Self::Hybrid(Hybrid::P256)),
            "MLKEM768-X25519" => Ok(Self::Hybrid(Hybrid::X25519)),
            "MLKEM1024-P384" => Ok(Self::Hybrid(Hybrid::P384)),
            _ => Err(Fault::kind("a lattice algorithm the shim does not name")),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Dsa(_) => "ML-DSA",
            Self::Kem(_) => "ML-KEM",
            Self::Hybrid(_) => "hybrid KEM",
        }
    }

    fn arcs(self) -> Result<&'static [u8], Fault> {
        match self {
            Self::Dsa(set) => Ok(set.arcs()),
            Self::Kem(set) => Ok(set.arcs()),
            Self::Hybrid(_) => Err(Fault::kind("a lattice algorithm with documents")),
        }
    }

    fn public_len(self) -> usize {
        match self {
            Self::Dsa(set) => set.public_len(),
            Self::Kem(set) => set.public_len(),
            Self::Hybrid(set) => set.public_len(),
        }
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn public(self, seed: &[u8]) -> Result<Vec<u8>, Fault> {
        match self {
            Self::Dsa(set) => Ok(set.public(&exact(seed, "ML-DSA seed must be 256 bits")?)),
            Self::Kem(set) => Ok(set.public(&exact(seed, "ML-KEM seed must be 512 bits")?)),
            Self::Hybrid(set) => Ok(set
                .derive(&exact(seed, "hybrid KEM seed must be 256 bits")?)?
                .public),
        }
    }

    fn raw(self, bytes: &[u8]) -> Result<(), Fault> {
        if bytes.len() == self.public_len() {
            Ok(())
        } else {
            Err(data(&format!(
                "{} public key has the wrong length",
                self.label()
            )))
        }
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn private(self, document: &[u8]) -> Result<Vec<u8>, Fault> {
        let label = self.label();
        let invalid = || data(&format!("invalid {label} private key"));
        let key = AnyRef::from_der(document).map_err(|_| invalid())?;
        match key.tag() {
            Tag::ContextSpecific {
                constructed: false,
                number: TagNumber(0),
            } => {
                let seed = key.value();
                match self {
                    Self::Dsa(_) => exact::<32>(seed, "ML-DSA seed must be 256 bits").map(drop),
                    Self::Kem(_) => exact::<64>(seed, "ML-KEM seed must be 512 bits").map(drop),
                    Self::Hybrid(_) => Err(invalid()),
                }?;
                Ok(seed.to_vec())
            }
            Tag::OctetString => Err(failed(
                "NotSupportedError",
                &format!("{label} private keys in the expandedKey format are not supported"),
            )),
            Tag::Sequence => {
                let (seed, expanded) = key
                    .sequence(|reader| {
                        Ok::<_, der::Error>((
                            <&OctetStringRef>::decode(reader)?,
                            <&OctetStringRef>::decode(reader)?,
                        ))
                    })
                    .map_err(|_| invalid())?;
                let (seed, expanded) = (seed.as_bytes(), expanded.as_bytes());
                let derived = match self {
                    Self::Dsa(set) => {
                        if expanded.len() != set.expanded_len() {
                            return Err(data("ML-DSA expandedKey has the wrong length"));
                        }
                        set.expanded(&exact(seed, "ML-DSA seed must be 256 bits")?)
                    }
                    Self::Kem(set) => set.expanded(&exact(seed, "ML-KEM seed must be 512 bits")?),
                    Self::Hybrid(_) => return Err(invalid()),
                };
                if derived != expanded {
                    return Err(data(&format!("{label} seed does not match expandedKey")));
                }
                Ok(seed.to_vec())
            }
            _ => Err(invalid()),
        }
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
fn context(bytes: &[u8]) -> Result<&[u8], Fault> {
    if bytes.len() > MAX_CONTEXT {
        return Err(operation(&format!(
            "ML-DSA context must be at most {MAX_CONTEXT} bytes"
        )));
    }
    Ok(bytes)
}

fn dsa(lattice: Lattice) -> Result<Dsa, Fault> {
    match lattice {
        Lattice::Dsa(set) => Ok(set),
        Lattice::Kem(_) | Lattice::Hybrid(_) => Err(Fault::kind("an ML-DSA algorithm")),
    }
}

pub(super) fn seed(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let public = lattice.public(call.bytes(1)?)?;
    Ok(call.uint8(&public))
}

pub(super) fn raw(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let bytes = call.bytes(1)?;
    lattice.raw(bytes)?;
    Ok(call.uint8(bytes))
}

pub(super) fn spki(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let label = lattice.label();
    let info = spki::SubjectPublicKeyInfoRef::from_der(call.bytes(1)?)
        .map_err(|_| data("invalid SubjectPublicKeyInfo document"))?;
    if info.algorithm.oid.as_bytes() != lattice.arcs()? {
        return Err(data(&format!(
            "SubjectPublicKeyInfo algorithm does not match the {label} parameter set"
        )));
    }
    if info.algorithm.parameters.is_some() {
        return Err(data("SubjectPublicKeyInfo parameters must not be present"));
    }
    let key = info
        .subject_public_key
        .as_bytes()
        .ok_or_else(|| data("SubjectPublicKeyInfo public key has unused bits"))?;
    lattice.raw(key)?;
    Ok(call.uint8(key))
}

pub(super) fn pkcs8(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let label = lattice.label();
    let info = pkcs8::PrivateKeyInfoRef::from_der(call.bytes(1)?)
        .map_err(|_| data("invalid PrivateKeyInfo document"))?;
    if info.algorithm.oid.as_bytes() != lattice.arcs()? {
        return Err(data(&format!(
            "PrivateKeyInfo algorithm does not match the {label} parameter set"
        )));
    }
    if info.algorithm.parameters.is_some() {
        return Err(data("PrivateKeyInfo parameters must not be present"));
    }
    let seed = lattice.private(info.private_key.as_bytes())?;
    Ok(call.uint8(&seed))
}

pub(super) fn export(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let format = call.text(1)?;
    let bytes = call.bytes(2)?;
    let arcs = lattice.arcs()?;
    let document = if format.str() == "pkcs8" {
        let length = u8::try_from(bytes.len()).map_err(|_| Fault::kind("a seed"))?;
        let seed = [&[0x80, length][..], bytes].concat();
        document::private(arcs, &Parameters::None, &seed)?
    } else {
        document::public(arcs, &Parameters::None, bytes)?
    };
    Ok(call.buffer(&document))
}

pub(super) fn sign(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let set = dsa(Lattice::decode(call, 0)?)?;
    let entropy = Entropy::open(call)?;
    let seed = exact(call.bytes(1)?, "ML-DSA seed must be 256 bits")?;
    let context = context(call.bytes(2)?)?;
    let signature = set
        .sign(&seed, context, call.bytes(3)?, &entropy)
        .ok_or_else(|| operation("ML-DSA signing failed"))?;
    Ok(call.buffer(&signature))
}

pub(super) fn verify(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let set = dsa(Lattice::decode(call, 0)?)?;
    let context = context(call.bytes(2)?)?;
    let valid = set.verify(call.bytes(1)?, context, call.bytes(3)?, call.bytes(4)?);
    Ok(Call::boolean_value(valid))
}

pub(super) fn encapsulate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let mut entropy = Entropy::open(call)?;
    let public = call.bytes(1)?;
    let (ciphertext, shared) = match lattice {
        Lattice::Kem(set) => set.encapsulate(public, &entropy)?,
        Lattice::Hybrid(set) => set.encapsulate(public, &mut entropy)?,
        Lattice::Dsa(_) => return Err(Fault::kind("a KEM algorithm")),
    };
    Ok(record(
        call,
        &[
            (c"sharedKey", Some(shared.as_slice())),
            (c"ciphertext", Some(ciphertext.as_slice())),
        ],
    ))
}

pub(super) fn decapsulate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let lattice = Lattice::decode(call, 0)?;
    let (seed, ciphertext) = (call.bytes(1)?, call.bytes(2)?);
    let shared = match lattice {
        Lattice::Kem(set) => {
            set.decapsulate(&exact(seed, "ML-KEM seed must be 512 bits")?, ciphertext)?
        }
        Lattice::Hybrid(set) => set.decapsulate(
            &exact(seed, "hybrid KEM seed must be 256 bits")?,
            ciphertext,
        )?,
        Lattice::Dsa(_) => return Err(Fault::kind("a KEM algorithm")),
    };
    Ok(call.buffer(&shared))
}
