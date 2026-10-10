use std::fmt;

use sha2::{Digest, Sha256};

use crate::hashing::domain;

const ACTOR_BYTES: usize = 16;
const GROUP_BYTES: usize = 24;
/// A group's identity and the operation's `u16` ordinal within it.
pub const OPERATION_BYTES: usize = 26;
const IDENTITY_KEY_BYTES: usize = 32;
/// An operation's identity and the scalar's `u16` offset within its insertion: every offset an
/// insertion of at most 65,536 scalars can name.
pub const SCALAR_BYTES: usize = 28;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Closed validation categories for fixed-width merge identities.
pub(crate) enum IdentityErrorCode {
    InvalidLength,
    InsertOrdinalOverflow,
    ZeroActor,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A rejected identity encoding or exhausted identity source.
pub(crate) struct IdentityError {
    code: IdentityErrorCode,
    message: &'static str,
}

impl IdentityError {
    const fn new(code: IdentityErrorCode, message: &'static str) -> Self {
        Self { code, message }
    }
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for IdentityError {}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct ActorId([u8; ACTOR_BYTES]);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// The fixed-width identity of one actor-authored atomic group.
pub struct GroupId([u8; GROUP_BYTES]);

impl GroupId {
    /// The greatest identity in byte order, which no group holds: a bound for ordered ranges.
    pub(crate) const MAX: Self = Self([0xff; GROUP_BYTES]);
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// The fixed-width identity of one ordinal operation in a group.
pub struct OperationId([u8; OPERATION_BYTES]);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct EncodedScalarId([u8; SCALAR_BYTES]);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A container identity branded separately from its creating operation.
pub struct ContainerId(OperationId);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A sequence element identity branded separately from its creating operation.
pub struct ElementId(OperationId);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A tree node identity branded separately from its creating operation.
pub struct NodeId(OperationId);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A causal position identity branded separately from its creating operation.
pub struct PositionId(OperationId);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A binding-facing text scalar identity.
pub struct ScalarId {
    /// The text insertion operation that created the scalar.
    pub operation_id: OperationId,
    /// The Unicode-scalar offset within the creating insertion.
    pub scalar_offset: u16,
}

/// One insertion's scalars from `first` through `last`, the way the wire spells a list of them:
/// a retraction or a mark is held as its runs, never one identity per scalar.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ScalarRun {
    pub operation_id: OperationId,
    pub first: u16,
    pub last: u16,
}

impl ScalarRun {
    /// Each scalar of the run, in offset order.
    pub fn scalars(self) -> impl Iterator<Item = ScalarId> {
        (self.first..=self.last).map(move |scalar_offset| ScalarId {
            operation_id: self.operation_id,
            scalar_offset,
        })
    }

    #[must_use]
    pub const fn first_scalar(self) -> ScalarId {
        ScalarId {
            operation_id: self.operation_id,
            scalar_offset: self.first,
        }
    }

    /// Whether `runs`, ascending by insertion and then offset as the wire requires, name `scalar`.
    #[must_use]
    pub fn named(runs: &[Self], scalar: ScalarId) -> bool {
        let at = runs.partition_point(|run| {
            (run.operation_id, run.first) <= (scalar.operation_id, scalar.scalar_offset)
        });
        at.checked_sub(1)
            .and_then(|at| runs.get(at))
            .is_some_and(|run| {
                run.operation_id == scalar.operation_id && scalar.scalar_offset <= run.last
            })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct IdentityKey([u8; IDENTITY_KEY_BYTES]);

impl ContainerId {
    #[must_use]
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl ElementId {
    #[must_use]
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl NodeId {
    #[must_use]
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl PositionId {
    #[must_use]
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl IdentityKey {
    pub(crate) const fn from_bytes(bytes: [u8; IDENTITY_KEY_BYTES]) -> Self {
        Self(bytes)
    }

    pub(crate) const fn as_bytes(&self) -> &[u8; IDENTITY_KEY_BYTES] {
        &self.0
    }
}

impl ActorId {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        let value: [u8; ACTOR_BYTES] = bytes.try_into().map_err(|_| {
            IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "actor must be exactly 16 bytes",
            )
        })?;
        if value.iter().all(|byte| *byte == 0) {
            return Err(IdentityError::new(
                IdentityErrorCode::ZeroActor,
                "actor must not be all-zero",
            ));
        }
        Ok(Self(value))
    }
}

impl GroupId {
    /// Decodes the binding boundary's exact 24-byte representation.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        if bytes.len() != GROUP_BYTES {
            return Err(IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "group id must be exactly 24 bytes",
            ));
        }
        ActorId::decode(&bytes[..ACTOR_BYTES])?;
        Ok(Self(bytes.try_into().map_err(|_| {
            IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "group id must be exactly 24 bytes",
            )
        })?))
    }

    #[must_use]
    pub(crate) fn from_parts(actor: ActorId, counter: u64) -> Self {
        let mut bytes = [0; GROUP_BYTES];
        bytes[..ACTOR_BYTES].copy_from_slice(&actor.0);
        bytes[ACTOR_BYTES..].copy_from_slice(&counter.to_be_bytes());
        Self(bytes)
    }

    /// The group `actor`'s `counter` names, as a clock spells it; `None` for the all-zero actor.
    #[must_use]
    pub fn of(actor: [u8; ACTOR_BYTES], counter: u64) -> Option<Self> {
        Some(Self::from_parts(ActorId::decode(&actor).ok()?, counter))
    }

    /// The bytes of the actor that wrote the group.
    #[must_use]
    pub fn actor(self) -> [u8; ACTOR_BYTES] {
        let mut actor = [0; ACTOR_BYTES];
        actor.copy_from_slice(&self.0[..ACTOR_BYTES]);
        actor
    }

    /// Returns the exact unsigned group counter.
    #[must_use]
    pub fn counter(self) -> u64 {
        let mut counter = [0; size_of::<u64>()];
        counter.copy_from_slice(&self.0[ACTOR_BYTES..]);
        u64::from_be_bytes(counter)
    }

    /// Borrows the authoritative fixed-width bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; GROUP_BYTES] {
        &self.0
    }
}

/// A group's bytes in hex: the name an observation spells it by, which orders as the bytes do.
impl fmt::Display for GroupId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&crate::bytes::hex(&self.0))
    }
}

/// An operation's bytes in hex, its group's name extended by its ordinal.
impl fmt::Display for OperationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&crate::bytes::hex(&self.0))
    }
}

/// A scalar's bytes in hex, its insertion's name extended by its offset.
impl fmt::Display for ScalarId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}{:04x}", self.operation_id, self.scalar_offset)
    }
}

impl OperationId {
    /// Returns the operation's zero-based group ordinal.
    #[must_use]
    pub(crate) const fn ordinal(&self) -> u16 {
        u16::from_be_bytes([self.0[GROUP_BYTES], self.0[GROUP_BYTES + 1]])
    }

    /// Decodes the binding boundary's exact 26-byte representation.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        if bytes.len() != OPERATION_BYTES {
            return Err(IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "operation id must be exactly 26 bytes",
            ));
        }
        GroupId::decode(&bytes[..GROUP_BYTES])?;
        Ok(Self(bytes.try_into().map_err(|_| {
            IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "operation id must be exactly 26 bytes",
            )
        })?))
    }

    /// Operation `ordinal` of `group`.
    #[must_use]
    pub fn of(group: GroupId, ordinal: u16) -> Self {
        let mut bytes = [0; OPERATION_BYTES];
        bytes[..GROUP_BYTES].copy_from_slice(group.as_bytes());
        bytes[GROUP_BYTES..].copy_from_slice(&ordinal.to_be_bytes());
        Self(bytes)
    }

    #[must_use]
    pub fn group(&self) -> GroupId {
        let mut group = [0; GROUP_BYTES];
        group.copy_from_slice(&self.0[..GROUP_BYTES]);
        GroupId(group)
    }

    /// Borrows the authoritative fixed-width bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; OPERATION_BYTES] {
        &self.0
    }
}

impl EncodedScalarId {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        if bytes.len() != SCALAR_BYTES {
            return Err(IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "scalar id must be exactly 28 bytes",
            ));
        }
        OperationId::decode(&bytes[..OPERATION_BYTES])?;
        Ok(Self(bytes.try_into().map_err(|_| {
            invalid_length("scalar id must be exactly 28 bytes")
        })?))
    }

    pub(crate) fn from_scalar_id(value: &ScalarId) -> Self {
        let mut bytes = [0; SCALAR_BYTES];
        bytes[..OPERATION_BYTES].copy_from_slice(value.operation_id.as_bytes());
        bytes[OPERATION_BYTES..].copy_from_slice(&value.scalar_offset.to_be_bytes());
        Self(bytes)
    }

    #[must_use]
    pub(crate) const fn as_bytes(&self) -> &[u8; SCALAR_BYTES] {
        &self.0
    }

    #[must_use]
    pub(crate) fn scalar_id(&self) -> ScalarId {
        let mut operation = [0; OPERATION_BYTES];
        operation.copy_from_slice(&self.0[..OPERATION_BYTES]);
        let mut scalar_offset = [0; size_of::<u16>()];
        scalar_offset.copy_from_slice(&self.0[OPERATION_BYTES..]);
        ScalarId {
            operation_id: OperationId(operation),
            scalar_offset: u16::from_be_bytes(scalar_offset),
        }
    }
}

fn invalid_length(message: &'static str) -> IdentityError {
    IdentityError::new(IdentityErrorCode::InvalidLength, message)
}

/// `value` framed by its length, so no part of a derivation can borrow its neighbour's bytes.
fn framed(value: &str) -> Result<(u32, &[u8]), IdentityError> {
    let bytes = value.as_bytes();
    let length =
        u32::try_from(bytes.len()).map_err(|_| invalid_length("text length does not fit u32"))?;
    Ok((length, bytes))
}

pub(crate) fn derive_identity_key(token_identifier: &str) -> Result<IdentityKey, IdentityError> {
    let (token_identifier_length, token_identifier) = framed(token_identifier)?;
    let mut hasher = Sha256::new();
    hasher.update(domain::AUTHENTICATED_IDENTITY);
    hasher.update(token_identifier_length.to_be_bytes());
    hasher.update(token_identifier);
    Ok(IdentityKey(hasher.finalize().into()))
}

pub(crate) fn derive_unauthenticated_identity_key() -> IdentityKey {
    IdentityKey(crate::hashing::sha256(&[domain::UNAUTHENTICATED_IDENTITY]))
}

pub(crate) fn derive_provisional_field_lineage(
    identity_key: &IdentityKey,
    mutation_id: &str,
    insert_ordinal: u64,
    table: &str,
    field: &str,
) -> Result<[u8; IDENTITY_KEY_BYTES], IdentityError> {
    let insert_ordinal = u32::try_from(insert_ordinal).map_err(|_| {
        IdentityError::new(
            IdentityErrorCode::InsertOrdinalOverflow,
            "insert ordinal does not fit u32",
        )
    })?;
    let (mutation_id_length, mutation_id) = framed(mutation_id)?;
    let (table_length, table) = framed(table)?;
    let (field_length, field) = framed(field)?;

    let mut hasher = Sha256::new();
    hasher.update(domain::PROVISIONAL_FIELD_LINEAGE);
    hasher.update(identity_key.as_bytes());
    hasher.update(mutation_id_length.to_be_bytes());
    hasher.update(mutation_id);
    hasher.update(insert_ordinal.to_be_bytes());
    hasher.update(table_length.to_be_bytes());
    hasher.update(table);
    hasher.update(field_length.to_be_bytes());
    hasher.update(field);
    Ok(hasher.finalize().into())
}

impl TryFrom<&[u8]> for OperationId {
    type Error = String;

    fn try_from(bytes: &[u8]) -> Result<Self, String> {
        Self::decode(bytes).map_err(|error| error.to_string())
    }
}
