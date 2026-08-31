use std::fmt;

use sha2::{Digest, Sha256};

const ACTOR_BYTES: usize = 16;
const GROUP_BYTES: usize = 24;
const OPERATION_BYTES: usize = 25;
const IDENTITY_KEY_BYTES: usize = 32;
const REPLAY_ID_BYTES_MAX: usize = 128;
const MUTATION_ID_BYTES_MAX: usize = 128;
const TABLE_BYTES_MAX: usize = 128;
const FIELD_BYTES_MAX: usize = 1_024;
const TOKEN_IDENTIFIER_BYTES_MAX: usize = 1_024;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the text merge engine")
)]
const SCALAR_BYTES: usize = 27;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the text merge engine")
)]
const MAX_SCALAR_OFFSET: u16 = 0x7fff;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the merge-engine authoring boundary")
)]
const ACTOR_MINT_ATTEMPTS: usize = 16;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
const FINGERPRINT_DOMAIN: &[u8] = b"convex-crdt/group-fingerprint/v1\0";
const OUTER_OWNER_DOMAIN: &[u8] = b"convex-crdt/outer-owner/v1\0";
const PROVISIONAL_LINEAGE_DOMAIN: &[u8] = b"convex-crdt/provisional-field-lineage/v1\0";
const AUTHENTICATED_IDENTITY_DOMAIN: &[u8] = b"convex-crdt/authenticated-identity/v1\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by crate-internal identity validation")
)]
/// Closed validation categories for fixed-width CRDT identities.
pub(crate) enum IdentityErrorCode {
    CounterExhausted,
    CounterOverflow,
    EntropyUnavailable,
    InvalidLength,
    InsertOrdinalOverflow,
    FieldTooLong,
    MutationIdTooLong,
    NonCanonicalText,
    OrdinalOverflow,
    ReplayIdTooLong,
    ScalarOffsetOverflow,
    TableTooLong,
    TokenIdentifierTooLong,
    ZeroActor,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by crate-internal identity diagnostics")
)]
impl IdentityErrorCode {
    /// Returns the language-neutral protocol spelling.
    #[must_use]
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::CounterExhausted => "counterExhausted",
            Self::CounterOverflow => "counterOverflow",
            Self::EntropyUnavailable => "entropyUnavailable",
            Self::InvalidLength => "invalidLength",
            Self::InsertOrdinalOverflow => "insertOrdinalOverflow",
            Self::FieldTooLong => "fieldTooLong",
            Self::MutationIdTooLong => "mutationIdTooLong",
            Self::NonCanonicalText => "nonCanonicalText",
            Self::OrdinalOverflow => "ordinalOverflow",
            Self::ReplayIdTooLong => "replayIdTooLong",
            Self::ScalarOffsetOverflow => "scalarOffsetOverflow",
            Self::TableTooLong => "tableTooLong",
            Self::TokenIdentifierTooLong => "tokenIdentifierTooLong",
            Self::ZeroActor => "zeroActor",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A rejected identity encoding or exhausted identity source.
pub(crate) struct IdentityError {
    code: IdentityErrorCode,
    message: &'static str,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by crate-internal identity validation")
)]
impl IdentityError {
    const fn new(code: IdentityErrorCode, message: &'static str) -> Self {
        Self { code, message }
    }

    /// Returns the closed error category.
    #[must_use]
    pub(crate) const fn code(&self) -> IdentityErrorCode {
        self.code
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

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// The fixed-width identity of one ordinal operation in a group.
pub struct OperationId([u8; OPERATION_BYTES]);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the text merge engine")
)]
pub(crate) struct EncodedScalarId([u8; SCALAR_BYTES]);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A container identity branded separately from its creating operation.
pub struct ContainerId(OperationId);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A sequence element identity branded separately from its creating operation.
pub struct ElementId(OperationId);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A tree node identity branded separately from its creating operation.
pub struct NodeId(OperationId);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A causal position identity branded separately from its creating operation.
pub struct PositionId(OperationId);

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// A binding-facing text scalar identity.
pub struct ScalarId {
    /// The text insertion operation that created the scalar.
    pub operation_id: OperationId,
    /// The Unicode-scalar offset within the creating insertion.
    pub scalar_offset: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
pub(crate) struct Fingerprint {
    pub(crate) length: u32,
    pub(crate) digest: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
pub(crate) enum RetryClassification {
    Duplicate,
    IdentityConflict,
    StaleEpoch,
    Unseen,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the durable counter allocator")
)]
pub(crate) struct CounterReservation {
    pub(crate) counter: u64,
    pub(crate) next_counter: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
pub(crate) struct OuterOwnerV1(String);

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted inserted-row resolution")
)]
pub(crate) struct ProvisionalFieldLineage(String);

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by authenticated hosted CRDT writes")
)]
pub(crate) struct IdentityKeyV1([u8; IDENTITY_KEY_BYTES]);

#[cfg_attr(not(test), expect(dead_code, reason = "consumed by the merge engine"))]
impl ContainerId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    pub(crate) const fn operation(&self) -> &OperationId {
        &self.0
    }
}

#[cfg_attr(not(test), expect(dead_code, reason = "consumed by the merge engine"))]
impl ElementId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    pub(crate) const fn operation(&self) -> &OperationId {
        &self.0
    }
}

#[cfg_attr(not(test), expect(dead_code, reason = "consumed by the merge engine"))]
impl NodeId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    pub(crate) const fn operation(&self) -> &OperationId {
        &self.0
    }
}

#[cfg_attr(not(test), expect(dead_code, reason = "consumed by the merge engine"))]
impl PositionId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    pub(crate) const fn operation(&self) -> &OperationId {
        &self.0
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement storage")
)]
impl OuterOwnerV1 {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted inserted-row resolution")
)]
impl ProvisionalFieldLineage {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by authenticated hosted CRDT writes")
)]
impl IdentityKeyV1 {
    pub(crate) const fn as_bytes(&self) -> &[u8; IDENTITY_KEY_BYTES] {
        &self.0
    }

    pub(crate) fn diagnostic(&self) -> String {
        format!("ik1_{}", hex(&self.0))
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

    #[cfg(test)]
    fn diagnostic(self) -> String {
        format!("a1_{}", hex(&self.0))
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the merge engine and bindings")
)]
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

    pub(crate) fn from_parts(actor: ActorId, counter: u64) -> Self {
        let mut bytes = [0; GROUP_BYTES];
        bytes[..ACTOR_BYTES].copy_from_slice(&actor.0);
        bytes[ACTOR_BYTES..].copy_from_slice(&counter.to_be_bytes());
        Self(bytes)
    }

    pub(crate) fn actor(self) -> ActorId {
        let mut actor = [0; ACTOR_BYTES];
        actor.copy_from_slice(&self.0[..ACTOR_BYTES]);
        ActorId(actor)
    }

    /// Returns the exact unsigned group counter.
    #[must_use]
    pub(crate) fn counter(self) -> u64 {
        let mut counter = [0; size_of::<u64>()];
        counter.copy_from_slice(&self.0[ACTOR_BYTES..]);
        u64::from_be_bytes(counter)
    }

    /// Borrows the authoritative fixed-width bytes.
    #[must_use]
    pub(crate) const fn as_bytes(&self) -> &[u8; GROUP_BYTES] {
        &self.0
    }

    /// Formats the canonical lowercase diagnostic spelling.
    #[must_use]
    pub(crate) fn diagnostic(self) -> String {
        format!("g1_{}_{:016x}", hex(&self.actor().0), self.counter())
    }

    /// Parses the canonical lowercase diagnostic spelling.
    pub(crate) fn parse_diagnostic(value: &str) -> Result<Self, IdentityError> {
        let mut parts = value.split('_');
        let (Some("g1"), Some(actor), Some(counter), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(noncanonical("group prefix is invalid"));
        };
        Ok(Self::from_parts(actor_part(actor)?, counter_part(counter)?))
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the merge engine and bindings")
)]
impl OperationId {
    /// Decodes the binding boundary's exact 25-byte representation.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        if bytes.len() != OPERATION_BYTES {
            return Err(IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "operation id must be exactly 25 bytes",
            ));
        }
        GroupId::decode(&bytes[..GROUP_BYTES])?;
        Ok(Self(bytes.try_into().map_err(|_| {
            IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "operation id must be exactly 25 bytes",
            )
        })?))
    }

    pub(crate) fn from_parts(group: GroupId, ordinal: u8) -> Self {
        let mut bytes = [0; OPERATION_BYTES];
        bytes[..GROUP_BYTES].copy_from_slice(group.as_bytes());
        bytes[GROUP_BYTES] = ordinal;
        Self(bytes)
    }

    pub(crate) fn group(&self) -> GroupId {
        let mut group = [0; GROUP_BYTES];
        group.copy_from_slice(&self.0[..GROUP_BYTES]);
        GroupId(group)
    }

    /// Returns the operation's zero-based group ordinal.
    #[must_use]
    pub(crate) const fn ordinal(&self) -> u8 {
        self.0[GROUP_BYTES]
    }

    /// Borrows the authoritative fixed-width bytes.
    #[must_use]
    pub(crate) const fn as_bytes(&self) -> &[u8; OPERATION_BYTES] {
        &self.0
    }

    /// Formats the canonical lowercase diagnostic spelling.
    #[must_use]
    pub(crate) fn diagnostic(&self) -> String {
        let group = self.group();
        format!(
            "o1_{}_{:016x}_{:02x}",
            hex(&group.actor().0),
            group.counter(),
            self.ordinal()
        )
    }

    /// Parses the canonical lowercase diagnostic spelling.
    pub(crate) fn parse_diagnostic(value: &str) -> Result<Self, IdentityError> {
        let mut parts = value.split('_');
        let (Some("o1"), Some(actor), Some(counter), Some(ordinal), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(noncanonical("operation prefix is invalid"));
        };
        Ok(Self::from_parts(
            GroupId::from_parts(actor_part(actor)?, counter_part(counter)?),
            ordinal_part(ordinal)?,
        ))
    }
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the text merge engine")
)]
impl EncodedScalarId {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        if bytes.len() != SCALAR_BYTES {
            return Err(IdentityError::new(
                IdentityErrorCode::InvalidLength,
                "scalar id must be exactly 27 bytes",
            ));
        }
        OperationId::decode(&bytes[..OPERATION_BYTES])?;
        let scalar_offset = u16::from_be_bytes(
            bytes[OPERATION_BYTES..]
                .try_into()
                .map_err(|_| invalid_length("scalar offset must be two bytes"))?,
        );
        checked_scalar_offset(scalar_offset)?;
        Ok(Self(bytes.try_into().map_err(|_| {
            invalid_length("scalar id must be exactly 27 bytes")
        })?))
    }

    pub(crate) fn from_scalar_id(value: &ScalarId) -> Result<Self, IdentityError> {
        let mut bytes = [0; SCALAR_BYTES];
        bytes[..OPERATION_BYTES].copy_from_slice(value.operation_id.as_bytes());
        bytes[OPERATION_BYTES..]
            .copy_from_slice(&checked_scalar_offset(value.scalar_offset)?.to_be_bytes());
        Ok(Self(bytes))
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

fn noncanonical(message: &'static str) -> IdentityError {
    IdentityError::new(IdentityErrorCode::NonCanonicalText, message)
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the text merge engine")
)]
fn checked_scalar_offset(value: u16) -> Result<u16, IdentityError> {
    if value > MAX_SCALAR_OFFSET {
        return Err(IdentityError::new(
            IdentityErrorCode::ScalarOffsetOverflow,
            "scalar offset exceeds the v1 text-operation limit",
        ));
    }
    Ok(value)
}

fn decode_hex(value: &str) -> Result<Vec<u8>, IdentityError> {
    if !value.len().is_multiple_of(2)
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(noncanonical("hex is not canonical lowercase text"));
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|_| noncanonical("hex is not UTF-8"))?;
            u8::from_str_radix(text, 16).map_err(|_| noncanonical("hex contains non-digits"))
        })
        .collect()
}

fn actor_part(value: &str) -> Result<ActorId, IdentityError> {
    if value.len() != 32 {
        return Err(noncanonical("actor text must be 32 lowercase hex digits"));
    }
    ActorId::decode(&decode_hex(value)?)
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by identity diagnostics")
)]
fn parse_actor_diagnostic(value: &str) -> Result<ActorId, IdentityError> {
    let mut parts = value.split('_');
    let (Some("a1"), Some(actor), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(noncanonical("actor prefix is invalid"));
    };
    actor_part(actor)
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by crate-internal diagnostic parsing")
)]
fn counter_part(value: &str) -> Result<u64, IdentityError> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(noncanonical("counter is not lowercase hex"));
    }
    let parsed = u128::from_str_radix(value, 16).map_err(|_| {
        IdentityError::new(
            IdentityErrorCode::CounterOverflow,
            "counter exceeds the parse envelope",
        )
    })?;
    let counter = u64::try_from(parsed).map_err(|_| {
        IdentityError::new(
            IdentityErrorCode::CounterOverflow,
            "counter does not fit u64",
        )
    })?;
    if value.len() != 16 {
        return Err(noncanonical("counter text must be 16 hex digits"));
    }
    Ok(counter)
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by crate-internal diagnostic parsing")
)]
fn ordinal_part(value: &str) -> Result<u8, IdentityError> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(noncanonical("ordinal is not lowercase hex"));
    }
    let parsed = u16::from_str_radix(value, 16).map_err(|_| {
        IdentityError::new(
            IdentityErrorCode::OrdinalOverflow,
            "ordinal exceeds the parse envelope",
        )
    })?;
    let ordinal = u8::try_from(parsed).map_err(|_| {
        IdentityError::new(
            IdentityErrorCode::OrdinalOverflow,
            "ordinal does not fit u8",
        )
    })?;
    if value.len() != 2 {
        return Err(noncanonical("ordinal text must be two hex digits"));
    }
    Ok(ordinal)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

fn bounded_text<'a>(
    value: &'a str,
    maximum: usize,
    code: IdentityErrorCode,
    message: &'static str,
) -> Result<(u32, &'a [u8]), IdentityError> {
    let bytes = value.as_bytes();
    if bytes.len() > maximum {
        return Err(IdentityError::new(code, message));
    }
    let length = u32::try_from(bytes.len())
        .map_err(|_| invalid_length("bounded text length does not fit u32"))?;
    Ok((length, bytes))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
pub(crate) fn derive_outer_owner(
    identity_key: &IdentityKeyV1,
    replay_id: &str,
) -> Result<OuterOwnerV1, IdentityError> {
    let (replay_id_length, replay_id) = bounded_text(
        replay_id,
        REPLAY_ID_BYTES_MAX,
        IdentityErrorCode::ReplayIdTooLong,
        "replayId exceeds 128 UTF-8 bytes",
    )?;
    let mut hasher = Sha256::new();
    hasher.update(OUTER_OWNER_DOMAIN);
    hasher.update(identity_key.as_bytes());
    hasher.update(replay_id_length.to_be_bytes());
    hasher.update(replay_id);
    Ok(OuterOwnerV1(format!("oo1_{}", hex(&hasher.finalize()))))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by authenticated hosted CRDT writes")
)]
pub(crate) fn derive_identity_key(token_identifier: &str) -> Result<IdentityKeyV1, IdentityError> {
    let (token_identifier_length, token_identifier) = bounded_text(
        token_identifier,
        TOKEN_IDENTIFIER_BYTES_MAX,
        IdentityErrorCode::TokenIdentifierTooLong,
        "tokenIdentifier exceeds 1024 UTF-8 bytes",
    )?;
    let mut hasher = Sha256::new();
    hasher.update(AUTHENTICATED_IDENTITY_DOMAIN);
    hasher.update(token_identifier_length.to_be_bytes());
    hasher.update(token_identifier);
    Ok(IdentityKeyV1(hasher.finalize().into()))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted inserted-row resolution")
)]
pub(crate) fn derive_provisional_field_lineage(
    identity_key: &IdentityKeyV1,
    mutation_id: &str,
    insert_ordinal: u64,
    table: &str,
    field: &str,
) -> Result<ProvisionalFieldLineage, IdentityError> {
    let insert_ordinal = u32::try_from(insert_ordinal).map_err(|_| {
        IdentityError::new(
            IdentityErrorCode::InsertOrdinalOverflow,
            "insert ordinal does not fit u32",
        )
    })?;
    let (mutation_id_length, mutation_id) = bounded_text(
        mutation_id,
        MUTATION_ID_BYTES_MAX,
        IdentityErrorCode::MutationIdTooLong,
        "mutationId exceeds 128 UTF-8 bytes",
    )?;
    let (table_length, table) = bounded_text(
        table,
        TABLE_BYTES_MAX,
        IdentityErrorCode::TableTooLong,
        "table exceeds 128 UTF-8 bytes",
    )?;
    let (field_length, field) = bounded_text(
        field,
        FIELD_BYTES_MAX,
        IdentityErrorCode::FieldTooLong,
        "field exceeds 1024 UTF-8 bytes",
    )?;

    let mut hasher = Sha256::new();
    hasher.update(PROVISIONAL_LINEAGE_DOMAIN);
    hasher.update(identity_key.as_bytes());
    hasher.update(mutation_id_length.to_be_bytes());
    hasher.update(mutation_id);
    hasher.update(insert_ordinal.to_be_bytes());
    hasher.update(table_length.to_be_bytes());
    hasher.update(table);
    hasher.update(field_length.to_be_bytes());
    hasher.update(field);
    Ok(ProvisionalFieldLineage(format!(
        "pf1_{}",
        hex(&hasher.finalize())
    )))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
pub(crate) fn fingerprint(bytes: &[u8]) -> Result<Fingerprint, IdentityError> {
    let length = u32::try_from(bytes.len())
        .map_err(|_| invalid_length("fingerprint length does not fit u32"))?;
    let mut hasher = Sha256::new();
    hasher.update(FINGERPRINT_DOMAIN);
    hasher.update(length.to_be_bytes());
    hasher.update(bytes);
    Ok(Fingerprint {
        length,
        digest: hasher.finalize().into(),
    })
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by hosted settlement classification")
)]
pub(crate) fn classify_retry(
    settled: Option<(Fingerprint, &OuterOwnerV1)>,
    canonical_bytes: &[u8],
    outer_owner: &OuterOwnerV1,
    authored_epoch: u64,
    active_epoch: u64,
) -> Result<RetryClassification, IdentityError> {
    if let Some((settled_fingerprint, settled_outer_owner)) = settled {
        if settled_outer_owner != outer_owner {
            return Ok(RetryClassification::IdentityConflict);
        }
        return Ok(if settled_fingerprint == fingerprint(canonical_bytes)? {
            RetryClassification::Duplicate
        } else {
            RetryClassification::IdentityConflict
        });
    }
    Ok(if authored_epoch == active_epoch {
        RetryClassification::Unseen
    } else {
        RetryClassification::StaleEpoch
    })
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the merge-engine authoring boundary")
)]
pub(crate) fn mint_actor(
    mut fill: impl FnMut(&mut [u8; ACTOR_BYTES]),
) -> Result<ActorId, IdentityError> {
    for _ in 0..ACTOR_MINT_ATTEMPTS {
        let mut value = [0; ACTOR_BYTES];
        fill(&mut value);
        if value.iter().any(|byte| *byte != 0) {
            return Ok(ActorId(value));
        }
    }
    Err(IdentityError::new(
        IdentityErrorCode::EntropyUnavailable,
        "entropy source produced only forbidden zero actor ids",
    ))
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the durable counter allocator")
)]
pub(crate) fn reserve_group_counter(
    next_counter: Option<u64>,
) -> Result<CounterReservation, IdentityError> {
    let counter = next_counter.ok_or_else(|| {
        IdentityError::new(
            IdentityErrorCode::CounterExhausted,
            "actor counter is exhausted",
        )
    })?;
    Ok(CounterReservation {
        counter,
        next_counter: counter.checked_add(1),
    })
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::*;

    fn vector_corpus() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../protocol/crdt/v1/identity/vectors.json"
        ))
        .expect("identity vectors decode")
    }

    fn vector_hex(value: &str) -> Vec<u8> {
        decode_hex(value).expect("vector hex is canonical")
    }

    fn vector_text(value: &serde_json::Value) -> String {
        if let Some(value) = value.as_str() {
            return value.to_owned();
        }
        let repeat = value["repeat"].as_str().expect("repeat is text");
        let count = usize::try_from(value["count"].as_u64().expect("count is u64"))
            .expect("count fits usize");
        let mut output = repeat.repeat(count);
        if let Some(suffix) = value["suffix"].as_str() {
            output.push_str(suffix);
        }
        output
    }

    fn vector_identity_key(corpus: &serde_json::Value, raw_hex: &str) -> IdentityKeyV1 {
        let vector = corpus["identityKeys"]
            .as_array()
            .expect("identity keys are an array")
            .iter()
            .find(|vector| vector["rawHex"] == raw_hex)
            .expect("outer inputs reference a derived identity key");
        derive_identity_key(&vector_text(&vector["tokenIdentifier"]))
            .expect("identity key vector is valid")
    }

    #[test]
    fn fingerprints_match_every_shared_vector() {
        let corpus = vector_corpus();
        for vector in corpus["fingerprints"]
            .as_array()
            .expect("fingerprints are an array")
        {
            let actual = fingerprint(&vector_hex(
                vector["canonicalHex"]
                    .as_str()
                    .expect("canonicalHex is text"),
            ))
            .expect("fingerprint should fit");
            assert_eq!(
                actual.length,
                u32::try_from(vector["length"].as_u64().expect("length is u64"))
                    .expect("length fits u32")
            );
            assert_eq!(
                hex(&actual.digest),
                vector["digestHex"].as_str().expect("digestHex is text")
            );
        }
        for vector in corpus["fingerprintComparisons"]
            .as_array()
            .expect("fingerprint comparisons are an array")
        {
            let left_digest: [u8; 32] = vector_hex(
                vector["left"]["digestHex"]
                    .as_str()
                    .expect("left digest is text"),
            )
            .try_into()
            .expect("left digest is 32 bytes");
            let right_digest: [u8; 32] = vector_hex(
                vector["right"]["digestHex"]
                    .as_str()
                    .expect("right digest is text"),
            )
            .try_into()
            .expect("right digest is 32 bytes");
            let left = Fingerprint {
                length: u32::try_from(
                    vector["left"]["length"]
                        .as_u64()
                        .expect("left length is u64"),
                )
                .expect("left length fits u32"),
                digest: left_digest,
            };
            let right = Fingerprint {
                length: u32::try_from(
                    vector["right"]["length"]
                        .as_u64()
                        .expect("right length is u64"),
                )
                .expect("right length fits u32"),
                digest: right_digest,
            };
            assert_eq!(
                left == right,
                vector["expected"].as_bool().expect("expected is boolean")
            );
        }
    }

    #[test]
    fn identity_keys_consume_every_shared_vector() {
        for vector in vector_corpus()["identityKeys"]
            .as_array()
            .expect("identity keys are an array")
        {
            let token_identifier = vector_text(&vector["tokenIdentifier"]);
            assert_eq!(
                token_identifier.len(),
                usize::try_from(
                    vector["tokenIdentifierUtf8Length"]
                        .as_u64()
                        .expect("UTF-8 length is u64")
                )
                .expect("UTF-8 length fits usize")
            );
            let actual = derive_identity_key(&token_identifier).expect("identity key is valid");
            assert_eq!(
                hex(actual.as_bytes()),
                vector["rawHex"].as_str().expect("rawHex is text")
            );
            assert_eq!(
                actual.diagnostic(),
                vector["expected"].as_str().expect("expected is text")
            );
        }
    }

    #[test]
    fn retry_requires_the_same_outer_owner() {
        let bytes = [0];
        let settled = fingerprint(&bytes).expect("fingerprint should fit");
        let identity_key = derive_identity_key("authenticated:one").expect("identity is valid");
        let owner_one = derive_outer_owner(&identity_key, "outer:one").expect("owner is valid");
        let owner_two = derive_outer_owner(&identity_key, "outer:two").expect("owner is valid");
        assert_eq!(
            classify_retry(Some((settled, &owner_one)), &bytes, &owner_two, 1, 1)
                .expect("classification should succeed"),
            RetryClassification::IdentityConflict
        );
    }

    #[test]
    fn lookup_scoped_settlement_metadata_is_classified_before_epoch() {
        let bytes = [0];
        let settled = fingerprint(&bytes).expect("fingerprint should fit");
        let identity_key = derive_identity_key("authenticated:one").expect("identity is valid");
        let outer_owner = derive_outer_owner(&identity_key, "outer").expect("owner is valid");
        assert_eq!(
            classify_retry(Some((settled, &outer_owner)), &bytes, &outer_owner, 1, 2,)
                .expect("classification should succeed"),
            RetryClassification::Duplicate
        );
        assert_eq!(
            classify_retry(Some((settled, &outer_owner)), &[1], &outer_owner, 1, 2,)
                .expect("classification should succeed"),
            RetryClassification::IdentityConflict
        );
        assert_eq!(
            classify_retry(None, &bytes, &outer_owner, 1, 2)
                .expect("classification should succeed"),
            RetryClassification::StaleEpoch
        );
    }

    #[test]
    fn operation_aliases_round_trip_without_cross_brand_construction() {
        let actor = ActorId::decode(&[1; ACTOR_BYTES]).expect("actor is nonzero");
        let operation = OperationId::from_parts(GroupId::from_parts(actor, 7), 3);
        let container = ContainerId::from_operation(operation.clone());
        let element = ElementId::from_operation(operation.clone());
        let node = NodeId::from_operation(operation.clone());
        let position = PositionId::from_operation(operation.clone());
        assert_eq!(container.operation(), &operation);
        assert_eq!(element.operation(), &operation);
        assert_eq!(node.operation(), &operation);
        assert_eq!(position.operation(), &operation);
    }

    #[test]
    fn outer_owners_consume_every_shared_vector() {
        let corpus = vector_corpus();
        for vector in corpus["outerOwners"]
            .as_array()
            .expect("outer owners are an array")
        {
            let identity_key = vector_identity_key(
                &corpus,
                vector["identityKeyHex"]
                    .as_str()
                    .expect("identityKeyHex is text"),
            );
            let replay_id = vector_text(&vector["replayId"]);
            assert_eq!(
                replay_id.len(),
                usize::try_from(
                    vector["replayIdUtf8Length"]
                        .as_u64()
                        .expect("UTF-8 length is u64")
                )
                .expect("UTF-8 length fits usize")
            );
            let actual =
                derive_outer_owner(&identity_key, &replay_id).expect("outer owner vector is valid");
            assert_eq!(
                actual.as_str(),
                vector["expected"].as_str().expect("expected is text")
            );
        }
        assert_eq!(
            corpus["outerOwners"][0]["expected"],
            corpus["outerOwners"][1]["expected"]
        );
        assert_ne!(
            corpus["outerOwners"][0]["irrelevant"],
            corpus["outerOwners"][1]["irrelevant"]
        );
    }

    #[test]
    fn provisional_lineages_consume_every_shared_vector() {
        let corpus = vector_corpus();
        for vector in corpus["provisionalLineages"]
            .as_array()
            .expect("provisional lineages are an array")
        {
            let identity_key = vector_identity_key(
                &corpus,
                vector["identityKeyHex"]
                    .as_str()
                    .expect("identityKeyHex is text"),
            );
            let mutation_id = vector_text(&vector["mutationId"]);
            let table = vector_text(&vector["table"]);
            let field = vector_text(&vector["field"]);
            assert_eq!(
                mutation_id.len(),
                usize::try_from(
                    vector["utf8Lengths"]["mutationId"]
                        .as_u64()
                        .expect("mutationId length is u64")
                )
                .expect("mutationId length fits usize")
            );
            assert_eq!(
                table.len(),
                usize::try_from(
                    vector["utf8Lengths"]["table"]
                        .as_u64()
                        .expect("table length is u64")
                )
                .expect("table length fits usize")
            );
            assert_eq!(
                field.len(),
                usize::try_from(
                    vector["utf8Lengths"]["field"]
                        .as_u64()
                        .expect("field length is u64")
                )
                .expect("field length fits usize")
            );
            let actual = derive_provisional_field_lineage(
                &identity_key,
                &mutation_id,
                vector["insertOrdinal"]
                    .as_u64()
                    .expect("insertOrdinal is u64"),
                &table,
                &field,
            )
            .expect("provisional lineage vector is valid");
            assert_eq!(
                actual.as_str(),
                vector["expected"].as_str().expect("expected is text")
            );
        }
        assert_eq!(
            corpus["provisionalLineages"][0]["expected"],
            corpus["provisionalLineages"][1]["expected"]
        );
        assert_ne!(
            corpus["provisionalLineages"][6]["expected"],
            corpus["provisionalLineages"][7]["expected"]
        );
    }

    #[test]
    fn derivations_reject_every_shared_invalid_bound() {
        for vector in vector_corpus()["invalidDerivations"]
            .as_array()
            .expect("invalid derivations are an array")
        {
            let error = match vector["kind"].as_str().expect("kind is text") {
                "identityKey" => derive_identity_key(&vector_text(&vector["tokenIdentifier"]))
                    .map(|_| ())
                    .expect_err("identity key vector must fail"),
                "outerOwner" => {
                    let identity_key = vector_identity_key(
                        &vector_corpus(),
                        vector["identityKeyHex"]
                            .as_str()
                            .expect("identityKeyHex is text"),
                    );
                    derive_outer_owner(&identity_key, &vector_text(&vector["replayId"]))
                        .map(|_| ())
                        .expect_err("outer owner vector must fail")
                }
                "provisionalLineage" => {
                    let identity_key = vector_identity_key(
                        &vector_corpus(),
                        vector["identityKeyHex"]
                            .as_str()
                            .expect("identityKeyHex is text"),
                    );
                    derive_provisional_field_lineage(
                        &identity_key,
                        &vector_text(&vector["mutationId"]),
                        vector["insertOrdinal"]
                            .as_u64()
                            .expect("insertOrdinal is u64"),
                        &vector_text(&vector["table"]),
                        &vector_text(&vector["field"]),
                    )
                    .map(|_| ())
                    .expect_err("provisional lineage vector must fail")
                }
                kind => panic!("unknown derivation kind {kind}"),
            };
            assert_eq!(
                error.code().as_str(),
                vector["code"].as_str().expect("code is text")
            );
        }
    }

    #[test]
    fn actor_minting_fails_closed_after_bounded_zero_draws() {
        let mut calls = 0;
        let error = mint_actor(|_| calls += 1).expect_err("zero draws must fail");
        assert_eq!(calls, ACTOR_MINT_ATTEMPTS);
        assert_eq!(error.code(), IdentityErrorCode::EntropyUnavailable);
    }

    #[test]
    fn actor_minting_redraws_zero_before_accepting_entropy() {
        let mut calls = 0;
        let actor = mint_actor(|target| {
            calls += 1;
            if calls == 2 {
                target.copy_from_slice(&[1; ACTOR_BYTES]);
            }
        })
        .expect("second draw is nonzero");
        assert_eq!(calls, 2);
        assert_eq!(actor, ActorId([1; ACTOR_BYTES]));
    }

    #[test]
    fn maximum_counter_is_reserved_once_before_actor_exhaustion() {
        assert_eq!(
            reserve_group_counter(Some(u64::MAX)).expect("maximum counter is valid"),
            CounterReservation {
                counter: u64::MAX,
                next_counter: None,
            }
        );
        assert_eq!(
            reserve_group_counter(None)
                .expect_err("an exhausted actor has no next counter")
                .code(),
            IdentityErrorCode::CounterExhausted
        );
    }

    #[test]
    fn actor_diagnostic_is_fixed_width() {
        let actor = ActorId::decode(&[1; ACTOR_BYTES]).expect("actor is nonzero");
        assert_eq!(actor.diagnostic(), "a1_01010101010101010101010101010101");
    }

    #[test]
    fn actors_consume_every_shared_vector() {
        let corpus = vector_corpus();
        for vector in corpus["valid"]
            .as_array()
            .expect("valid identities are an array")
        {
            let actor = ActorId::decode(&vector_hex(
                vector["actorHex"].as_str().expect("actorHex is text"),
            ))
            .expect("actor is valid");
            assert_eq!(
                actor.diagnostic(),
                vector["actorText"].as_str().expect("actorText is text")
            );
        }
        for vector in corpus["invalidBytes"]
            .as_array()
            .expect("invalid bytes are an array")
            .iter()
            .filter(|vector| vector["kind"] == "actor")
        {
            let error = ActorId::decode(&vector_hex(
                vector["inputHex"].as_str().expect("inputHex is text"),
            ))
            .expect_err("actor vector must fail");
            assert_eq!(
                error.code().as_str(),
                vector["code"].as_str().expect("code is text")
            );
        }
        for vector in corpus["invalidText"]
            .as_array()
            .expect("invalid text is an array")
            .iter()
            .filter(|vector| vector["kind"] == "actor")
        {
            let error =
                parse_actor_diagnostic(vector["value"].as_str().expect("actor diagnostic is text"))
                    .expect_err("actor diagnostic must fail");
            assert_eq!(
                error.code().as_str(),
                vector["code"].as_str().expect("code is text")
            );
        }
    }

    #[test]
    fn scalar_encoding_rejects_offsets_outside_v1() {
        let actor = ActorId::decode(&[1; ACTOR_BYTES]).expect("actor is nonzero");
        let scalar = ScalarId {
            operation_id: OperationId::from_parts(GroupId::from_parts(actor, 0), 0),
            scalar_offset: 32_768,
        };
        assert_eq!(
            EncodedScalarId::from_scalar_id(&scalar)
                .expect_err("offset is outside v1")
                .code(),
            IdentityErrorCode::ScalarOffsetOverflow
        );
    }

    #[test]
    fn scalar_identities_consume_every_shared_vector() {
        for vector in vector_corpus()["valid"]
            .as_array()
            .expect("valid identities are an array")
        {
            let bytes = vector_hex(vector["scalarHex"].as_str().expect("scalarHex is text"));
            let scalar = EncodedScalarId::decode(&bytes).expect("scalar identity is valid");
            assert_eq!(scalar.as_bytes(), bytes.as_slice());
            assert_eq!(
                u64::from(scalar.scalar_id().scalar_offset),
                vector["scalarOffset"].as_u64().expect("offset is u64")
            );
        }
    }

    #[test]
    fn scalar_decoder_rejects_every_shared_invalid_width() {
        for vector in vector_corpus()["invalidBytes"]
            .as_array()
            .expect("invalid bytes are an array")
            .iter()
            .filter(|vector| vector["kind"] == "scalar")
        {
            let error = EncodedScalarId::decode(&vector_hex(
                vector["inputHex"].as_str().expect("inputHex is text"),
            ))
            .expect_err("scalar vector must fail");
            assert_eq!(
                error.code().as_str(),
                vector["code"].as_str().expect("code is text")
            );
        }
    }

    #[test]
    fn fixed_width_group_and_operation_identities_consume_shared_vectors() {
        for vector in vector_corpus()["valid"]
            .as_array()
            .expect("valid identities are an array")
        {
            let group_bytes = vector_hex(vector["groupHex"].as_str().expect("groupHex is text"));
            let operation_bytes = vector_hex(vector["opHex"].as_str().expect("opHex is text"));
            let group = GroupId::decode(&group_bytes).expect("group is valid");
            let operation = OperationId::decode(&operation_bytes).expect("operation is valid");
            assert_eq!(
                group.counter().to_string(),
                vector["counter"].as_str().expect("counter is text")
            );
            assert_eq!(
                u64::from(operation.ordinal()),
                vector["ordinal"].as_u64().expect("ordinal is u64")
            );
            assert_eq!(group.as_bytes(), group_bytes.as_slice());
            assert_eq!(operation.as_bytes(), operation_bytes.as_slice());
            assert_eq!(
                group.diagnostic(),
                vector["groupText"].as_str().expect("groupText is text")
            );
            assert_eq!(
                operation.diagnostic(),
                vector["opText"].as_str().expect("opText is text")
            );
            assert_eq!(
                GroupId::parse_diagnostic(vector["groupText"].as_str().expect("groupText is text")),
                Ok(group)
            );
            assert_eq!(
                OperationId::parse_diagnostic(vector["opText"].as_str().expect("opText is text")),
                Ok(operation)
            );
        }
    }

    #[test]
    fn group_and_operation_codecs_reject_shared_invalid_vectors() {
        let corpus = vector_corpus();
        for vector in corpus["invalidBytes"]
            .as_array()
            .expect("invalid bytes are an array")
            .iter()
            .filter(|vector| vector["kind"] == "group" || vector["kind"] == "op")
        {
            let bytes = vector_hex(vector["inputHex"].as_str().expect("inputHex is text"));
            let error = match vector["kind"].as_str().expect("kind is text") {
                "group" => GroupId::decode(&bytes)
                    .map(|_| ())
                    .expect_err("group vector must fail"),
                "op" => OperationId::decode(&bytes)
                    .map(|_| ())
                    .expect_err("operation vector must fail"),
                kind => panic!("unknown identity kind {kind}"),
            };
            assert_eq!(
                error.code().as_str(),
                vector["code"].as_str().expect("code is text")
            );
        }
        for vector in corpus["invalidText"]
            .as_array()
            .expect("invalid text is an array")
            .iter()
            .filter(|vector| vector["kind"] == "group" || vector["kind"] == "op")
        {
            let value = vector["value"].as_str().expect("value is text");
            let error = match vector["kind"].as_str().expect("kind is text") {
                "group" => GroupId::parse_diagnostic(value)
                    .map(|_| ())
                    .expect_err("group text vector must fail"),
                "op" => OperationId::parse_diagnostic(value)
                    .map(|_| ())
                    .expect_err("operation text vector must fail"),
                kind => panic!("unknown identity kind {kind}"),
            };
            assert_eq!(
                error.code().as_str(),
                vector["code"].as_str().expect("code is text")
            );
        }
    }

    #[test]
    fn shared_group_order_and_u64_values_are_exact() {
        let corpus = vector_corpus();
        let mut values: Vec<_> = corpus["valid"]
            .as_array()
            .expect("valid identities are an array")
            .iter()
            .collect();
        values.sort_by(|left, right| {
            GroupId::decode(&vector_hex(
                left["groupHex"].as_str().expect("groupHex is text"),
            ))
            .expect("left group is valid")
            .cmp(
                &GroupId::decode(&vector_hex(
                    right["groupHex"].as_str().expect("groupHex is text"),
                ))
                .expect("right group is valid"),
            )
        });
        assert_eq!(
            values
                .iter()
                .map(|vector| vector["name"].as_str().expect("name is text"))
                .collect::<Vec<_>>(),
            corpus["ordering"]
                .as_array()
                .expect("ordering is an array")
                .iter()
                .map(|name| name.as_str().expect("ordering name is text"))
                .collect::<Vec<_>>()
        );
        let exact = values
            .iter()
            .find(|vector| vector["name"] == "above-javascript-safe-integer")
            .expect("exactness vector");
        assert_eq!(
            GroupId::decode(&vector_hex(
                exact["groupHex"].as_str().expect("groupHex is text")
            ))
            .expect("exact group is valid")
            .counter(),
            9_007_199_254_740_993
        );
    }

    #[test]
    fn shared_operation_order_is_group_then_unsigned_ordinal() {
        let corpus = vector_corpus();
        let mut values: Vec<_> = corpus["operationOrdering"]["items"]
            .as_array()
            .expect("operation ordering items are an array")
            .iter()
            .collect();
        values.sort_by(|left, right| {
            OperationId::decode(&vector_hex(left["opHex"].as_str().expect("opHex is text")))
                .expect("left operation is valid")
                .cmp(
                    &OperationId::decode(&vector_hex(
                        right["opHex"].as_str().expect("opHex is text"),
                    ))
                    .expect("right operation is valid"),
                )
        });
        assert_eq!(
            values
                .iter()
                .map(|vector| vector["name"].as_str().expect("name is text"))
                .collect::<Vec<_>>(),
            corpus["operationOrdering"]["expected"]
                .as_array()
                .expect("operation ordering expected is an array")
                .iter()
                .map(|name| name.as_str().expect("expected name is text"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn byte_order_matches_tuple_order() {
        assert_eq!(
            GroupId::decode(&[1; GROUP_BYTES])
                .expect("group is valid")
                .cmp(&GroupId::decode(&[2; GROUP_BYTES]).expect("group is valid")),
            Ordering::Less
        );
    }
}
