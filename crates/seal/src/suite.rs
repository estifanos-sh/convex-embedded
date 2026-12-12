use hpke::{Deserializable as _, Serializable as _};
use value::{Digest, Domain, Hasher, Reader, Refusal};

use crate::layout::Public;
use crate::wrap::wrappable;
use crate::{Kem, SealError};

/// docs/spec/fields/sealed.yaml, Suited
pub const PUBLIC: usize = 1216;
/// docs/spec/sync/seal.yaml, Wrapped
pub const ENCAPSULATED: usize = 1120;

/// docs/spec/fields/sealed.yaml, Suited
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suite {
    /// docs/spec/fields/sealed.yaml, Suited; docs/spec/sync/seal.yaml, Wrapped
    Hybrid,
}

impl Suite {
    /// docs/spec/fields/sealed.yaml, Suited
    pub const NEWEST: Self = Self::Hybrid;

    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::Hybrid => 2,
        }
    }

    /// docs/spec/fields/sealed.yaml, Suited
    pub const fn decode(number: u32) -> Result<Self, SealError> {
        match number {
            2 => Ok(Self::Hybrid),
            other => Err(SealError::unsuited(other)),
        }
    }

    /// docs/spec/fields/sealed.yaml, Suited
    pub fn leading(bytes: &[u8]) -> Result<Self, SealError> {
        Self::decode(Reader::new(bytes).u32().map_err(SealError::layout)?)
    }
}

/// docs/spec/fields/sealed.yaml, Suited
pub fn read<T>(
    bytes: &[u8],
    decode: fn(&mut Reader<'_>) -> Result<T, Refusal>,
) -> Result<T, SealError> {
    match Suite::leading(bytes)? {
        Suite::Hybrid => {}
    }
    let mut input = Reader::new(bytes);
    let read = decode(&mut input).map_err(SealError::layout)?;
    input.finish().map_err(SealError::layout)?;
    Ok(read)
}

/// docs/spec/fields/sealed.yaml, Suited; docs/spec/sync/seal.yaml, Wrapped
pub(crate) fn public(public: &Public) -> Result<<Kem as hpke::Kem>::PublicKey, SealError> {
    match Suite::decode(public.suite)? {
        Suite::Hybrid => {
            let reached = public.key.len() == PUBLIC
                && public
                    .key
                    .get(PUBLIC - 32..)
                    .and_then(|half| <&[u8; 32]>::try_from(half).ok())
                    .is_some_and(wrappable);
            if !reached {
                return Err(SealError::malformed("a recipient"));
            }
            <Kem as hpke::Kem>::PublicKey::from_bytes(&public.key)
                .map_err(|_| SealError::malformed("a recipient"))
        }
    }
}

/// docs/spec/sync/seal.yaml, Published
#[must_use]
pub fn named(public: &Public) -> Digest {
    let mut hash = Hasher::new(Domain::SEAL_RECIPIENT);
    hash.fixed(&public.suite.to_le_bytes()).bytes(&public.key);
    hash.finish()
}

/// docs/spec/sync/seal.yaml, Published
pub(crate) fn published(key: &<Kem as hpke::Kem>::PublicKey) -> Public {
    Public {
        suite: Suite::NEWEST.number(),
        key: key.to_bytes().to_vec(),
    }
}
