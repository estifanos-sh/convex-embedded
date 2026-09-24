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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct IdentityKey([u8; IDENTITY_KEY_BYTES]);

impl ContainerId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl ElementId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl NodeId {
    pub(crate) fn from_operation(operation: OperationId) -> Self {
        Self(operation)
    }

    #[must_use]
    pub const fn operation(&self) -> &OperationId {
        &self.0
    }
}

impl PositionId {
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
    use std::cmp::Ordering;

    use super::*;
    use crate::bytes::hex;

    fn vector_corpus() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../protocol/merge/identity/vectors.json"
        ))
        .expect("identity vectors decode")
    }

    /// The fixture's spelling of a rejection.
    fn code(error: &IdentityError) -> &'static str {
        match error.code {
            IdentityErrorCode::InvalidLength => "invalidLength",
            IdentityErrorCode::InsertOrdinalOverflow => "insertOrdinalOverflow",
            IdentityErrorCode::FieldTooLong => "fieldTooLong",
            IdentityErrorCode::MutationIdTooLong => "mutationIdTooLong",
            IdentityErrorCode::ScalarOffsetOverflow => "scalarOffsetOverflow",
            IdentityErrorCode::TableTooLong => "tableTooLong",
            IdentityErrorCode::TokenIdentifierTooLong => "tokenIdentifierTooLong",
            IdentityErrorCode::ZeroActor => "zeroActor",
        }
    }

    fn vector_hex(value: &str) -> Vec<u8> {
        crate::bytes::decode_hex(value).expect("vector hex is canonical")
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

    fn vector_identity_key(corpus: &serde_json::Value, raw_hex: &str) -> IdentityKey {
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
        }
    }

    #[test]
    fn operation_aliases_round_trip_without_cross_brand_construction() {
        let actor = ActorId::decode(&[1; ACTOR_BYTES]).expect("actor is nonzero");
        let operation = OperationId::from_parts(GroupId::from_parts(actor, 7), 3);
        let container = ContainerId::from_operation(operation);
        let element = ElementId::from_operation(operation);
        let node = NodeId::from_operation(operation);
        let position = PositionId::from_operation(operation);
        assert_eq!(container.operation(), &operation);
        assert_eq!(element.operation(), &operation);
        assert_eq!(node.operation(), &operation);
        assert_eq!(position.operation(), &operation);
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
                format!("pf_{}", hex(&actual)),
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
                "outerOwner" => continue,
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
            assert_eq!(code(&error), vector["code"].as_str().expect("code is text"));
        }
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
                hex(&actor.0),
                vector["actorHex"].as_str().expect("actorHex is text")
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
            assert_eq!(code(&error), vector["code"].as_str().expect("code is text"));
        }
    }

    #[test]
    fn scalar_encoding_rejects_offsets_outside_limit() {
        let actor = ActorId::decode(&[1; ACTOR_BYTES]).expect("actor is nonzero");
        let scalar = ScalarId {
            operation_id: OperationId::from_parts(GroupId::from_parts(actor, 0), 0),
            scalar_offset: 32_768,
        };
        assert_eq!(
            EncodedScalarId::from_scalar_id(&scalar)
                .expect_err("offset is outside the limit")
                .code,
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
            assert_eq!(code(&error), vector["code"].as_str().expect("code is text"));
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
            assert_eq!(code(&error), vector["code"].as_str().expect("code is text"));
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
