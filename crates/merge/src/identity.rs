use std::fmt;

use sha2::{Digest, Sha256};

use crate::hashing::domain;

const ACTOR_BYTES: usize = 16;
const GROUP_BYTES: usize = 24;
const OPERATION_BYTES: usize = 25;
const IDENTITY_KEY_BYTES: usize = 32;
const MUTATION_ID_BYTES_MAX: usize = 128;
const TABLE_BYTES_MAX: usize = 128;
const FIELD_BYTES_MAX: usize = 1_024;
const TOKEN_IDENTIFIER_BYTES_MAX: usize = 1_024;
const SCALAR_BYTES: usize = 27;
const MAX_SCALAR_OFFSET: u16 = 0x7fff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Closed validation categories for fixed-width merge identities.
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(crate) enum IdentityErrorCode {
    InvalidLength,
    InsertOrdinalOverflow,
    FieldTooLong,
    MutationIdTooLong,
    ScalarOffsetOverflow,
    TableTooLong,
    TokenIdentifierTooLong,
    ZeroActor,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A rejected identity encoding or exhausted identity source.
#[cfg_attr(feature = "testkit", visibility::make(pub))]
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
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(crate) struct ActorId([u8; ACTOR_BYTES]);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// The fixed-width identity of one actor-authored atomic group.
pub struct GroupId([u8; GROUP_BYTES]);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
/// The fixed-width identity of one ordinal operation in a group.
pub struct OperationId([u8; OPERATION_BYTES]);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct IdentityKey([u8; IDENTITY_KEY_BYTES]);

impl ContainerId {
    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    pub(crate) const fn as_bytes(&self) -> &[u8; ACTOR_BYTES] {
        &self.0
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
}

impl OperationId {
    /// Returns the operation's zero-based group ordinal.
    #[must_use]
    pub(crate) const fn ordinal(&self) -> u8 {
        self.0[GROUP_BYTES]
    }

    /// Decodes the binding boundary's exact 25-byte representation.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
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

fn checked_scalar_offset(value: u16) -> Result<u16, IdentityError> {
    if value > MAX_SCALAR_OFFSET {
        return Err(IdentityError::new(
            IdentityErrorCode::ScalarOffsetOverflow,
            "scalar offset exceeds the text-operation limit",
        ));
    }
    Ok(value)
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

pub(crate) fn derive_identity_key(token_identifier: &str) -> Result<IdentityKey, IdentityError> {
    let (token_identifier_length, token_identifier) = bounded_text(
        token_identifier,
        TOKEN_IDENTIFIER_BYTES_MAX,
        IdentityErrorCode::TokenIdentifierTooLong,
        "tokenIdentifier exceeds 1024 UTF-8 bytes",
    )?;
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

#[cfg(test)]
mod tests {
    use hegel::{generators as gs, Hegel, Settings, TestCase};

    use super::*;

    fn settings() -> Settings {
        Settings::new()
            .test_cases(300)
            .derandomize(true)
            .database(None)
    }

    fn bytes(tc: &TestCase, length: usize) -> Vec<u8> {
        tc.draw(
            gs::vecs(gs::integers::<u8>())
                .min_size(length)
                .max_size(length),
        )
    }

    fn actor(tc: &TestCase) -> ActorId {
        let mut raw = bytes(tc, ACTOR_BYTES);
        raw[ACTOR_BYTES - 1] |= 1;
        ActorId::decode(&raw).expect("a nonzero actor")
    }

    fn text(tc: &TestCase, most: usize) -> String {
        tc.draw(gs::text().max_size(most))
    }

    /// Every fixed-width identity decodes exactly its own width, round-trips its bytes, and
    /// refuses any other width as `invalidLength`; an actor refuses only the all-zero spelling.
    #[test]
    fn fixed_width_identities_decode_exactly_their_width() {
        Hegel::new(|tc: TestCase| {
            let raw = tc.draw(gs::vecs(gs::integers::<u8>()).max_size(32));
            let width = |expected: usize, result: Result<Vec<u8>, IdentityError>| match result {
                Ok(decoded) => {
                    assert_eq!(raw.len(), expected);
                    assert_eq!(decoded, raw);
                }
                Err(error) if raw.len() != expected => {
                    assert_eq!(error.code, IdentityErrorCode::InvalidLength);
                }
                Err(error) if raw[..ACTOR_BYTES].iter().all(|byte| *byte == 0) => {
                    assert_eq!(error.code, IdentityErrorCode::ZeroActor);
                }
                Err(error) => {
                    assert_eq!(expected, SCALAR_BYTES);
                    assert!(
                        u16::from_be_bytes([raw[OPERATION_BYTES], raw[OPERATION_BYTES + 1]])
                            > MAX_SCALAR_OFFSET
                    );
                    assert_eq!(error.code, IdentityErrorCode::ScalarOffsetOverflow);
                }
            };
            width(
                ACTOR_BYTES,
                ActorId::decode(&raw).map(|actor| actor.0.to_vec()),
            );
            width(
                GROUP_BYTES,
                GroupId::decode(&raw).map(|group| group.as_bytes().to_vec()),
            );
            width(
                OPERATION_BYTES,
                OperationId::decode(&raw).map(|operation| operation.as_bytes().to_vec()),
            );
            width(
                SCALAR_BYTES,
                EncodedScalarId::decode(&raw).map(|scalar| scalar.as_bytes().to_vec()),
            );
        })
        .settings(settings())
        .run();
    }

    /// Group order is actor then counter, operation order is group then unsigned ordinal, and
    /// both are byte order, with every u64 counter exact.
    #[test]
    fn identity_order_is_tuple_order_and_byte_order() {
        Hegel::new(|tc: TestCase| {
            let (left, right) = (actor(&tc), actor(&tc));
            let counters = (
                tc.draw(gs::integers::<u64>()),
                tc.draw(gs::integers::<u64>()),
            );
            let ordinals = (tc.draw(gs::integers::<u8>()), tc.draw(gs::integers::<u8>()));
            let groups = (
                GroupId::from_parts(left, counters.0),
                GroupId::from_parts(right, counters.1),
            );
            assert_eq!(groups.0.counter(), counters.0);
            assert_eq!(
                groups.0.cmp(&groups.1),
                (left.0, counters.0).cmp(&(right.0, counters.1))
            );
            assert_eq!(
                groups.0.cmp(&groups.1),
                groups.0.as_bytes().cmp(groups.1.as_bytes())
            );
            let operations = (
                OperationId::from_parts(groups.0, ordinals.0),
                OperationId::from_parts(groups.1, ordinals.1),
            );
            assert_eq!(operations.0.ordinal(), ordinals.0);
            assert_eq!(operations.0.group(), groups.0);
            assert_eq!(
                operations.0.cmp(&operations.1),
                (groups.0, ordinals.0).cmp(&(groups.1, ordinals.1))
            );
            assert_eq!(
                operations.0.cmp(&operations.1),
                operations.0.as_bytes().cmp(operations.1.as_bytes())
            );
            let operation = operations.0;
            assert_eq!(
                ContainerId::from_operation(operation).operation(),
                &operation
            );
            assert_eq!(ElementId::from_operation(operation).operation(), &operation);
            assert_eq!(NodeId::from_operation(operation).operation(), &operation);
            assert_eq!(
                PositionId::from_operation(operation).operation(),
                &operation
            );
        })
        .settings(settings())
        .run();
    }

    /// A scalar identity encodes any offset up to its limit and round-trips it, and refuses one
    /// past it.
    #[test]
    fn scalar_identities_round_trip_every_offset_under_the_limit() {
        Hegel::new(|tc: TestCase| {
            let operation = OperationId::from_parts(
                GroupId::from_parts(actor(&tc), tc.draw(gs::integers::<u64>())),
                tc.draw(gs::integers::<u8>()),
            );
            let scalar_offset = tc.draw(gs::integers::<u16>());
            let scalar = ScalarId {
                operation_id: operation,
                scalar_offset,
            };
            match EncodedScalarId::from_scalar_id(&scalar) {
                Ok(encoded) => {
                    assert!(scalar_offset <= MAX_SCALAR_OFFSET);
                    let decoded = EncodedScalarId::decode(encoded.as_bytes()).expect("decodes");
                    assert_eq!(decoded.scalar_id(), scalar);
                }
                Err(error) => {
                    assert!(scalar_offset > MAX_SCALAR_OFFSET);
                    assert_eq!(error.code, IdentityErrorCode::ScalarOffsetOverflow);
                }
            }
        })
        .settings(settings())
        .run();
    }

    /// Each derivation refuses exactly the inputs past its bounds, with the bound's own code,
    /// and separates inputs that differ in any part.
    #[test]
    fn derivations_refuse_exactly_their_bounds() {
        Hegel::new(|tc: TestCase| {
            let token = text(&tc, 1_100);
            match derive_identity_key(&token) {
                Ok(_) => assert!(token.len() <= TOKEN_IDENTIFIER_BYTES_MAX),
                Err(error) => {
                    assert!(token.len() > TOKEN_IDENTIFIER_BYTES_MAX);
                    assert_eq!(error.code, IdentityErrorCode::TokenIdentifierTooLong);
                }
            }
            let key = IdentityKey::from_bytes(
                bytes(&tc, IDENTITY_KEY_BYTES)
                    .try_into()
                    .expect("thirty-two bytes"),
            );
            let (mutation, table, field) = (text(&tc, 140), text(&tc, 140), text(&tc, 1_100));
            let ordinal = tc.draw(gs::integers::<u64>().max_value(u64::from(u32::MAX) + 2));
            let derived =
                derive_provisional_field_lineage(&key, &mutation, ordinal, &table, &field);
            let expected = if u32::try_from(ordinal).is_err() {
                Some(IdentityErrorCode::InsertOrdinalOverflow)
            } else if mutation.len() > MUTATION_ID_BYTES_MAX {
                Some(IdentityErrorCode::MutationIdTooLong)
            } else if table.len() > TABLE_BYTES_MAX {
                Some(IdentityErrorCode::TableTooLong)
            } else if field.len() > FIELD_BYTES_MAX {
                Some(IdentityErrorCode::FieldTooLong)
            } else {
                None
            };
            assert_eq!(derived.as_ref().err().map(|error| error.code), expected);
            if let Ok(lineage) = derived {
                let moved = format!("{table}x");
                if moved.len() <= TABLE_BYTES_MAX {
                    assert_ne!(
                        derive_provisional_field_lineage(&key, &mutation, ordinal, &moved, &field),
                        Ok(lineage)
                    );
                }
                let shifted = format!("{mutation}{table}");
                if shifted.len() <= MUTATION_ID_BYTES_MAX && !table.is_empty() {
                    assert_ne!(
                        derive_provisional_field_lineage(&key, &shifted, ordinal, "", &field),
                        Ok(lineage),
                        "a length-framed part cannot borrow its neighbour's bytes"
                    );
                }
            }
        })
        .settings(settings())
        .run();
    }
}
