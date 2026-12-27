//! docs/spec/runtime/engine.yaml, Crypto

use std::marker::PhantomData;

use der::asn1::OctetStringRef;
use der::{AnyRef, Decode, Tag, TagNumber, Tagged};
use ml_dsa::{MlDsa44, MlDsa65, MlDsa87};
#[expect(deprecated, reason = "docs/spec/runtime/engine.yaml, Crypto")]
use ml_kem::ExpandedKeyEncoding;
use ml_kem::array::sizes::U64;
use ml_kem::{
    Decapsulate, Encapsulate, FromSeed, KeyExport, MlKem512, MlKem768, MlKem1024, TryKeyInit,
};
use sha3::{Digest, Sha3_256};
use shake::{ExtendableOutput, Shake256, Update, XofReader};

use super::algorithm::Algorithm;
use super::document::{self, Refusals, refusals};
use super::edwards::X25519;
use super::key::{Document, Key, Members, Scheme, Sealed, with_private};
use super::{Entropy, Member, base64url, curve, data, failed, operation, record};
use crate::native::{Call, Fault};
use crate::value::Held;

/// docs/spec/runtime/engine.yaml, Crypto
const MAX_CONTEXT: usize = 255;

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) struct Lattice {
    family: &'static Family,
    public_len: usize,
    set: &'static dyn Set,
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Family {
    label: &'static str,
    spki: Refusals,
    pkcs8: Refusals,
}

macro_rules! family {
    ($name:ident, $label:literal) => {
        const $name: Family = Family {
            label: $label,
            spki: refusals!(
                data,
                "SubjectPublicKeyInfo",
                concat!("does not match the ", $label, " parameter set")
            ),
            pkcs8: refusals!(
                data,
                "PrivateKeyInfo",
                concat!("does not match the ", $label, " parameter set")
            ),
        };
    };
}

/// docs/spec/runtime/engine.yaml, Crypto
trait Set: Sync {
    fn length(&self) -> usize;

    fn public(&self, seed: &[u8]) -> Result<Vec<u8>, Fault>;

    fn arcs(&self) -> Result<&'static [u8], Fault> {
        Err(undocumented())
    }

    fn check(&self, _seed: &[u8]) -> Result<(), Fault> {
        Err(undocumented())
    }

    fn expand(&self, _seed: &[u8], _expanded: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(undocumented())
    }

    fn sign(&self, _call: &mut Call<'_>, _seed: &[u8], _data: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unsigning())
    }

    fn verify(
        &self,
        _call: &Call<'_>,
        _public: &[u8],
        _data: &[u8],
        _signature: &[u8],
    ) -> Result<bool, Fault> {
        Err(unsigning())
    }

    fn encapsulate(
        &self,
        _public: &[u8],
        _entropy: &mut Entropy,
    ) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        Err(unencapsulating())
    }

    fn decapsulate(&self, _seed: &[u8], _ciphertext: &[u8]) -> Result<Vec<u8>, Fault> {
        Err(unencapsulating())
    }
}

/// docs/spec/runtime/engine.yaml, Crypto
pub(super) trait Group: Sync {
    fn scalar(&self, seed: &[u8]) -> Option<(Vec<u8>, Vec<u8>)>;

    fn shared(&self, secret: &[u8], element: &[u8]) -> Option<Vec<u8>>;
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Dsa<P> {
    arcs: &'static [u8],
    expanded_len: usize,
    parameters: PhantomData<fn() -> P>,
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Kem<P> {
    arcs: &'static [u8],
    parameters: PhantomData<fn() -> P>,
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Hybrid {
    kem: &'static Lattice,
    ciphertext_len: usize,
    group: &'static dyn Group,
    element_len: usize,
    seed_len: usize,
    domain: &'static [u8],
}

/// docs/spec/runtime/engine.yaml, Crypto
struct Derived {
    kem: [u8; 64],
    scalar: Vec<u8>,
    public: Vec<u8>,
}

family!(ML_DSA, "ML-DSA");
family!(ML_KEM, "ML-KEM");
family!(HYBRID, "hybrid KEM");

pub(super) const DSA_44: Lattice = Lattice {
    family: &ML_DSA,
    public_len: 1312,
    set: &Dsa::<MlDsa44> {
        arcs: &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x11],
        expanded_len: 2560,
        parameters: PhantomData,
    },
};

pub(super) const DSA_65: Lattice = Lattice {
    family: &ML_DSA,
    public_len: 1952,
    set: &Dsa::<MlDsa65> {
        arcs: &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x12],
        expanded_len: 4032,
        parameters: PhantomData,
    },
};

pub(super) const DSA_87: Lattice = Lattice {
    family: &ML_DSA,
    public_len: 2592,
    set: &Dsa::<MlDsa87> {
        arcs: &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x13],
        expanded_len: 4896,
        parameters: PhantomData,
    },
};

pub(super) const KEM_512: Lattice = Lattice {
    family: &ML_KEM,
    public_len: 800,
    set: &Kem::<MlKem512> {
        arcs: &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04, 0x01],
        parameters: PhantomData,
    },
};

pub(super) const KEM_768: Lattice = Lattice {
    family: &ML_KEM,
    public_len: 1184,
    set: &Kem::<MlKem768> {
        arcs: &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04, 0x02],
        parameters: PhantomData,
    },
};

pub(super) const KEM_1024: Lattice = Lattice {
    family: &ML_KEM,
    public_len: 1568,
    set: &Kem::<MlKem1024> {
        arcs: &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04, 0x03],
        parameters: PhantomData,
    },
};

pub(super) const HYBRID_P256: Lattice = Lattice {
    family: &HYBRID,
    public_len: KEM_768.public_len + 65,
    set: &Hybrid {
        kem: &KEM_768,
        ciphertext_len: 1088,
        group: &curve::P256,
        element_len: 65,
        seed_len: 128,
        domain: b"MLKEM768-P256",
    },
};

pub(super) const HYBRID_X25519: Lattice = Lattice {
    family: &HYBRID,
    public_len: KEM_768.public_len + 32,
    set: &Hybrid {
        kem: &KEM_768,
        ciphertext_len: 1088,
        group: &X25519,
        element_len: 32,
        seed_len: 32,
        domain: br"\.//^\",
    },
};

pub(super) const HYBRID_P384: Lattice = Lattice {
    family: &HYBRID,
    public_len: KEM_1024.public_len + 97,
    set: &Hybrid {
        kem: &KEM_1024,
        ciphertext_len: 1568,
        group: &curve::P384,
        element_len: 97,
        seed_len: 48,
        domain: b"MLKEM1024-P384",
    },
};

#[cold]
#[optimize(size)]
#[inline(never)]
fn undocumented() -> Fault {
    Fault::kind("a lattice algorithm with documents")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsigning() -> Fault {
    Fault::kind("an ML-DSA algorithm")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unencapsulating() -> Fault {
    Fault::kind("a KEM algorithm")
}

fn exact<const N: usize>(bytes: &[u8], message: &str) -> Result<[u8; N], Fault> {
    <[u8; N]>::try_from(bytes).map_err(|_| data(message))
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

/// docs/spec/runtime/engine.yaml, Crypto
fn encoded(seed: &[u8]) -> Result<Vec<u8>, Fault> {
    let length = u8::try_from(seed.len()).map_err(|_| Fault::kind("a seed"))?;
    Ok([&[0x80, length][..], seed].concat())
}

impl<P: ml_dsa::MlDsaParams> Dsa<P> {
    fn seed(seed: &[u8]) -> Result<ml_dsa::Seed, Fault> {
        Ok(ml_dsa::Seed::from(exact::<32>(
            seed,
            "ML-DSA seed must be 256 bits",
        )?))
    }
}

impl<P: ml_dsa::MlDsaParams> Set for Dsa<P> {
    fn length(&self) -> usize {
        32
    }

    fn public(&self, seed: &[u8]) -> Result<Vec<u8>, Fault> {
        let seed = Self::seed(seed)?;
        Ok(ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed)
            .verifying_key()
            .encode()
            .to_vec())
    }

    fn arcs(&self) -> Result<&'static [u8], Fault> {
        Ok(self.arcs)
    }

    fn check(&self, seed: &[u8]) -> Result<(), Fault> {
        Self::seed(seed).map(drop)
    }

    fn expand(&self, seed: &[u8], expanded: &[u8]) -> Result<Vec<u8>, Fault> {
        if expanded.len() != self.expanded_len {
            return Err(data("ML-DSA expandedKey has the wrong length"));
        }
        let seed = Self::seed(seed)?;
        #[expect(deprecated, reason = "docs/spec/runtime/engine.yaml, Crypto")]
        let derived = ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed).to_expanded();
        Ok(derived.to_vec())
    }

    fn sign(&self, call: &mut Call<'_>, seed: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        let entropy = Entropy::open(call)?;
        let seed = Self::seed(seed)?;
        let context = context(call.bytes(4)?)?;
        ml_dsa::ExpandedSigningKey::<P>::from_seed(&seed)
            .sign_randomized(data, context, &mut entropy.rng())
            .ok()
            .map(|signature| signature.encode().to_vec())
            .ok_or_else(|| operation("ML-DSA signing failed"))
    }

    fn verify(
        &self,
        call: &Call<'_>,
        public: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool, Fault> {
        let context = context(call.bytes(4)?)?;
        let key = ml_dsa::EncodedVerifyingKey::<P>::try_from(public)
            .ok()
            .map(|key| ml_dsa::VerifyingKey::<P>::decode(&key));
        let signature = ml_dsa::EncodedSignature::<P>::try_from(signature)
            .ok()
            .and_then(|signature| ml_dsa::Signature::<P>::decode(&signature));
        Ok(key
            .zip(signature)
            .is_some_and(|(key, signature)| key.verify_with_context(data, context, &signature)))
    }
}

impl<P> Kem<P> {
    fn seed(seed: &[u8]) -> Result<ml_kem::Seed, Fault> {
        Ok(ml_kem::Seed::from(exact::<64>(
            seed,
            "ML-KEM seed must be 512 bits",
        )?))
    }
}

#[expect(deprecated, reason = "docs/spec/runtime/engine.yaml, Crypto")]
impl<P> Set for Kem<P>
where
    P: FromSeed<SeedSize = U64>,
    P::DecapsulationKey: Decapsulate<Kem = P> + ExpandedKeyEncoding,
    P::EncapsulationKey: Encapsulate<Kem = P>,
{
    fn length(&self) -> usize {
        64
    }

    fn public(&self, seed: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok(P::from_seed(&Self::seed(seed)?).1.to_bytes().to_vec())
    }

    fn arcs(&self) -> Result<&'static [u8], Fault> {
        Ok(self.arcs)
    }

    fn check(&self, seed: &[u8]) -> Result<(), Fault> {
        Self::seed(seed).map(drop)
    }

    fn expand(&self, seed: &[u8], _expanded: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok(P::from_seed(&Self::seed(seed)?)
            .0
            .to_expanded_bytes()
            .to_vec())
    }

    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn encapsulate(
        &self,
        public: &[u8],
        entropy: &mut Entropy,
    ) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        let invalid = || operation("ML-KEM encapsulation key is invalid");
        let key = ml_kem::Key::<P::EncapsulationKey>::try_from(public).map_err(|_| invalid())?;
        let key = <P::EncapsulationKey as TryKeyInit>::new(&key).map_err(|_| invalid())?;
        let (ciphertext, shared) = key.encapsulate_with_rng(&mut entropy.rng());
        Ok((ciphertext.to_vec(), shared.to_vec()))
    }

    fn decapsulate(&self, seed: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Fault> {
        let seed = Self::seed(seed)?;
        let ciphertext = ml_kem::Ciphertext::<P>::try_from(ciphertext)
            .map_err(|_| operation("ML-KEM ciphertext has the wrong length"))?;
        Ok(P::from_seed(&seed).0.decapsulate(&ciphertext).to_vec())
    }
}

impl Hybrid {
    /// docs/spec/runtime/engine.yaml, Crypto
    fn scalar(&self, seed: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        self.group
            .scalar(seed)
            .ok_or_else(|| operation("seed does not contain an elliptic curve private key"))
    }

    fn shared(&self, secret: &[u8], element: &[u8]) -> Result<Vec<u8>, Fault> {
        self.group
            .shared(secret, element)
            .ok_or_else(|| operation("invalid elliptic curve point"))
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn derive(&self, seed: &[u8]) -> Result<Derived, Fault> {
        let seed = exact::<32>(seed, "hybrid KEM seed must be 256 bits")?;
        let mut full = vec![0u8; 64 + self.seed_len];
        let mut shake = Shake256::default();
        shake.update(&seed);
        shake.finalize_xof().read(&mut full);
        let (kem, group) = full.split_at(64);
        let kem =
            <[u8; 64]>::try_from(kem).map_err(|_| operation("hybrid KEM operation failed"))?;
        let (scalar, element) = self.scalar(group)?;
        let public = [self.kem.set.public(&kem)?, element].concat();
        Ok(Derived {
            kem,
            scalar,
            public,
        })
    }

    fn combine(&self, kem: &[u8], group: &[u8], ciphertext: &[u8], element: &[u8]) -> Vec<u8> {
        Sha3_256::new()
            .chain_update(kem)
            .chain_update(group)
            .chain_update(ciphertext)
            .chain_update(element)
            .chain_update(self.domain)
            .finalize()
            .to_vec()
    }
}

impl Set for Hybrid {
    fn length(&self) -> usize {
        32
    }

    fn public(&self, seed: &[u8]) -> Result<Vec<u8>, Fault> {
        Ok(self.derive(seed)?.public)
    }

    /// docs/spec/runtime/engine.yaml, Crypto, Entropy
    fn encapsulate(
        &self,
        public: &[u8],
        entropy: &mut Entropy,
    ) -> Result<(Vec<u8>, Vec<u8>), Fault> {
        let (public, element) = public.split_at(self.kem.public_len);
        let (mut ciphertext, kem) = self.kem.set.encapsulate(public, entropy)?;
        let mut seed = vec![0u8; self.seed_len];
        entropy.fill(&mut seed)?;
        let (ephemeral, sent) = self.scalar(&seed)?;
        let group = self.shared(&ephemeral, element)?;
        let shared = self.combine(&kem, &group, &sent, element);
        ciphertext.extend_from_slice(&sent);
        Ok((ciphertext, shared))
    }

    fn decapsulate(&self, seed: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Fault> {
        let derived = self.derive(seed)?;
        if ciphertext.len() != self.ciphertext_len + self.element_len {
            return Err(operation("hybrid KEM ciphertext has the wrong length"));
        }
        let (kem_ciphertext, sent) = ciphertext.split_at(self.ciphertext_len);
        let kem = self.kem.set.decapsulate(&derived.kem, kem_ciphertext)?;
        let group = self.shared(&derived.scalar, sent)?;
        let element = &derived.public[self.kem.public_len..];
        Ok(self.combine(&kem, &group, sent, element))
    }
}

impl Lattice {
    fn raw(&self, bytes: &[u8]) -> Result<(), Fault> {
        if bytes.len() == self.public_len {
            Ok(())
        } else {
            Err(data(&format!(
                "{} public key has the wrong length",
                self.family.label
            )))
        }
    }

    /// docs/spec/runtime/engine.yaml, Crypto
    fn seed(&self, document: &[u8]) -> Result<Vec<u8>, Fault> {
        let label = self.family.label;
        let invalid = || data(&format!("invalid {label} private key"));
        let key = AnyRef::from_der(document).map_err(|_| invalid())?;
        match key.tag() {
            Tag::ContextSpecific {
                constructed: false,
                number: TagNumber(0),
            } => {
                let seed = key.value();
                self.set.check(seed)?;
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
                if self.set.expand(seed, expanded)? != expanded {
                    return Err(data(&format!("{label} seed does not match expandedKey")));
                }
                Ok(seed.to_vec())
            }
            _ => Err(invalid()),
        }
    }

    fn spki(&self, document: &[u8]) -> Result<Vec<u8>, Fault> {
        let info = spki::SubjectPublicKeyInfoRef::from_der(document)
            .map_err(|_| data("invalid SubjectPublicKeyInfo document"))?;
        document::checked(&info.algorithm, self.set.arcs()?, &self.family.spki)?;
        let key = info
            .subject_public_key
            .as_bytes()
            .ok_or_else(|| data("SubjectPublicKeyInfo public key has unused bits"))?;
        self.raw(key)?;
        Ok(key.to_vec())
    }

    fn pkcs8(&self, document: &[u8]) -> Result<Vec<u8>, Fault> {
        let info = pkcs8::PrivateKeyInfoRef::from_der(document)
            .map_err(|_| data("invalid PrivateKeyInfo document"))?;
        document::checked(&info.algorithm, self.set.arcs()?, &self.family.pkcs8)?;
        self.seed(info.private_key.as_bytes())
    }

    fn private(&self, seed: Vec<u8>) -> Result<Key, Fault> {
        let public = self.set.public(&seed)?;
        Ok(Key::private(seed, public))
    }
}

impl Scheme for Lattice {
    fn import(&self, format: &str, bytes: &[u8]) -> Result<Key, Fault> {
        match format {
            "spki" => self.spki(bytes).map(Key::public),
            "pkcs8" => self.private(self.pkcs8(bytes)?),
            "raw-public" => {
                self.raw(bytes)?;
                Ok(Key::public(bytes.to_vec()))
            }
            _ => self.private(bytes.to_vec()),
        }
    }

    fn public(&self, secret: &[u8]) -> Result<Vec<u8>, Fault> {
        self.set.public(secret)
    }

    fn document<'a>(
        &self,
        secret: Option<&'a [u8]>,
        public: &'a [u8],
        _exponent: &[u8],
    ) -> Result<Document<'a>, Fault> {
        Document::bare(self.set.arcs()?, secret, public, encoded)
    }

    fn members(
        &self,
        _call: &Call<'_>,
        secret: Option<&[u8]>,
        public: &[u8],
    ) -> Result<Members, Fault> {
        let members = vec![(c"pub", base64url(public))];
        Ok(with_private(members, c"priv", secret))
    }

    fn generate(&self, call: &mut Call<'_>) -> Result<Key, Fault> {
        let mut entropy = Entropy::open(call)?;
        let mut seed = vec![0u8; self.set.length()];
        entropy.fill(&mut seed)?;
        self.private(seed)
    }

    fn sign(&self, call: &mut Call<'_>, key: &[u8], data: &[u8]) -> Result<Vec<u8>, Fault> {
        self.set.sign(call, key, data)
    }

    fn verify(
        &self,
        call: &Call<'_>,
        key: &[u8],
        data: &[u8],
        signature: &[u8],
    ) -> Result<bool, Fault> {
        self.set.verify(call, key, data, signature)
    }

    fn encapsulate(&self, call: &mut Call<'_>) -> Result<Sealed, Fault> {
        let mut entropy = Entropy::open(call)?;
        let public = call.bytes(1)?;
        let (ciphertext, shared) = self.set.encapsulate(public, &mut entropy)?;
        Ok(Sealed { shared, ciphertext })
    }

    fn decapsulate(&self, call: &Call<'_>) -> Result<Vec<u8>, Fault> {
        let (seed, ciphertext) = (call.bytes(1)?, call.bytes(2)?);
        self.set.decapsulate(seed, ciphertext)
    }
}

pub(super) fn encapsulate<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    let sealed = scheme.encapsulate(call)?;
    let members = [
        (c"sharedKey", Member::Bytes(&sealed.shared)),
        (c"ciphertext", Member::Bytes(&sealed.ciphertext)),
    ];
    record(call, &mut members.into_iter())
}

pub(super) fn decapsulate<'c>(call: &mut Call<'c>) -> Result<Held<'c>, Fault> {
    let scheme = Algorithm::decode(call, 0)?.scheme();
    Ok(call.ctx.buffer(&scheme.decapsulate(call)?)?)
}
