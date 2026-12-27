//! docs/spec/sync/link.yaml, Decoded, Chunked

use std::fmt;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::de::{self, Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};
use storage::json::{Decoder, Raw, Seed};

use super::{IdentityVersion, QueryId, QuerySetVersion, SessionRequestSeqNumber, Value};
use crate::{RemoteError, RemoteResult};

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

impl Timestamp {
    pub(crate) fn nanos(self) -> i64 {
        self.0.cast_signed()
    }

    pub fn decode(nanos: u64) -> RemoteResult<Self> {
        (nanos <= i64::MAX.unsigned_abs())
            .then_some(Self(nanos))
            .ok_or_else(|| RemoteError::protocol("timestamp past i64::MAX"))
    }

    pub(super) fn encode(self) -> String {
        STANDARD.encode(self.0.to_le_bytes())
    }

    fn unencode(text: &str) -> RemoteResult<Self> {
        let mut bytes = [0_u8; 9];
        let eight = match STANDARD.decode_slice(text, &mut bytes) {
            Ok(8) => bytes.first_chunk::<8>().copied(),
            _ => None,
        }
        .ok_or_else(|| RemoteError::protocol("a timestamp must be eight base64 bytes"))?;
        Self::decode(u64::from_le_bytes(eight))
    }
}

impl From<Timestamp> for u64 {
    fn from(ts: Timestamp) -> Self {
        ts.0
    }
}

impl From<Timestamp> for i64 {
    fn from(ts: Timestamp) -> Self {
        ts.nanos()
    }
}

/// docs/spec/sync/link.yaml, Chains
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct StateVersion {
    pub query_set: QuerySetVersion,
    pub identity: IdentityVersion,
    pub ts: Timestamp,
}

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogLinesMessage(pub Vec<String>);

#[derive(Clone, PartialEq, Eq)]
pub struct Returned(::value::Shared);

impl Returned {
    pub fn read(text: &str) -> RemoteResult<Self> {
        let shared = storage::json::shared(text)
            .map_err(|error| RemoteError::protocol(&error.to_string()))?;
        Ok(Self(shared))
    }

    #[must_use]
    pub fn written(value: &Value) -> Self {
        Self(::value::Shared::from(value))
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    #[must_use]
    pub const fn shared(&self) -> &::value::Shared {
        &self.0
    }

    pub fn value(&self) -> RemoteResult<Value> {
        Value::decode(self.bytes()).map_err(|refusal| RemoteError::protocol(&refusal.to_string()))
    }
}

impl fmt::Debug for Returned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match Value::decode(self.bytes()) {
            Ok(value) => value.fmt(f),
            Err(_) => f.write_str("an encoding"),
        }
    }
}

/// docs/spec/errors/redaction.yaml, Data
#[derive(Clone, PartialEq)]
pub struct ConvexError {
    pub message: String,
    pub data: Value,
}

impl fmt::Debug for ConvexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#?}", self.message)
    }
}

#[derive(Clone, PartialEq)]
pub enum FunctionResult {
    Value(Returned),
    /// docs/spec/errors/redaction.yaml, Redacted
    ErrorMessage(String),
    /// docs/spec/errors/redaction.yaml, Data
    ConvexError(ConvexError),
}

impl fmt::Debug for FunctionResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Value(value) => f.debug_tuple("Value").field(value).finish(),
            Self::ErrorMessage(error) => f.write_str(error),
            Self::ConvexError(error) => f.debug_tuple("ConvexError").field(error).finish(),
        }
    }
}

impl FunctionResult {
    #[must_use]
    pub fn encoded(&self) -> Option<Vec<u8>> {
        let Self::Value(value) = self else {
            return None;
        };
        Some(value.bytes().to_vec())
    }

    /// docs/spec/sync/link.yaml, Results
    pub(super) fn digest(&self) -> [u8; 32] {
        let mut hash = value::Hasher::new(value::Domain::FUNCTION_RESULT);
        match self {
            Self::Value(value) => hash.fixed(&[0]).bytes(value.bytes()),
            Self::ErrorMessage(message) => hash.fixed(&[1]).fixed(message.as_bytes()),
            Self::ConvexError(error) => hash
                .fixed(&[2])
                .bytes(error.message.as_bytes())
                .value(&error.data),
        };
        hash.finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateModification {
    QueryUpdated {
        query_id: QueryId,
        /// docs/spec/sync/pages.yaml, Transport
        value: Box<str>,
        log_lines: LogLinesMessage,
        journal: Option<String>,
    },
    QueryFailed {
        query_id: QueryId,
        error_message: String,
        log_lines: LogLinesMessage,
        journal: Option<String>,
        error_data: Option<Value>,
    },
    QueryRemoved {
        query_id: QueryId,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ServerMessage {
    Transition {
        start_version: StateVersion,
        end_version: StateVersion,
        modifications: Vec<StateModification>,
    },
    /// docs/spec/sync/link.yaml, Chunked
    TransitionChunk {
        chunk: String,
        part_number: u32,
        total_parts: u32,
        transition_id: String,
    },
    MutationResponse {
        request_id: SessionRequestSeqNumber,
        result: FunctionResult,
        ts: Option<Timestamp>,
        log_lines: LogLinesMessage,
    },
    ActionResponse {
        request_id: SessionRequestSeqNumber,
        result: FunctionResult,
        log_lines: LogLinesMessage,
    },
    AuthError {
        error_message: String,
        base_version: Option<IdentityVersion>,
        auth_update_attempted: Option<bool>,
    },
    FatalError {
        error_message: String,
    },
    Ping,
}

struct Name {
    known: &'static [&'static str],
    unknown: Option<&'static str>,
}

impl Name {
    const fn field(known: &'static [&'static str]) -> Self {
        Self {
            known,
            unknown: None,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Name {
    type Value = Option<&'static str>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Name {
    type Value = Option<&'static str>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(if self.unknown.is_some() {
            "a type"
        } else {
            "a field name"
        })
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        let found = self.known.iter().copied().find(|known| *known == name);
        match (found, self.unknown) {
            (None, Some(unknown)) => Err(E::custom(unknown)),
            _ => Ok(found),
        }
    }
}

struct Stamp;

impl Visitor<'_> for Stamp {
    type Value = Timestamp;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a timestamp")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Timestamp, E> {
        Timestamp::unencode(text).map_err(E::custom)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_str(Stamp)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn missing() -> RemoteError {
    RemoteError::protocol("a sync message lacks a required field")
}

fn required<T>(field: Option<T>) -> RemoteResult<T> {
    field.ok_or_else(missing)
}

fn count(field: Option<i64>) -> RemoteResult<u32> {
    u32::try_from(required(field)?)
        .map_err(|_| RemoteError::protocol("a sync message field is out of range"))
}

#[derive(Default)]
struct Versioned {
    query_set: Option<i64>,
    identity: Option<i64>,
    ts: Option<Timestamp>,
}

impl<'de> Deserialize<'de> for StateVersion {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_map(Versioned::default())
    }
}

impl<'de> Visitor<'de> for Versioned {
    type Value = StateVersion;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a state version")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut fields: A) -> Result<StateVersion, A::Error> {
        while let Some(key) = fields.next_key_seed(Name::field(&["querySet", "identity", "ts"]))? {
            match key {
                Some("querySet") => self.query_set = fields.next_value()?,
                Some("identity") => self.identity = fields.next_value()?,
                Some("ts") => self.ts = fields.next_value()?,
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        self.version().map_err(de::Error::custom)
    }
}

impl Versioned {
    fn version(self) -> RemoteResult<StateVersion> {
        Ok(StateVersion {
            query_set: count(self.query_set)?,
            identity: count(self.identity)?,
            ts: required(self.ts)?,
        })
    }
}

#[derive(Default)]
struct Modified {
    kind: Option<&'static str>,
    query_id: Option<i64>,
    value: Option<Box<str>>,
    log_lines: Option<Vec<String>>,
    error_message: Option<String>,
    error_data: Option<Value>,
    /// docs/spec/queries/pagination.yaml, Journal
    journal: Option<String>,
}

impl Modified {
    const KEYS: &[&str] = &[
        "type",
        "queryId",
        "value",
        "logLines",
        "errorMessage",
        "errorData",
        "journal",
    ];

    const KINDS: Name = Name {
        known: &["QueryUpdated", "QueryFailed", "QueryRemoved"],
        unknown: Some("unknown state modification"),
    };

    fn modification(self) -> RemoteResult<StateModification> {
        let kind = required(self.kind)?;
        let query_id = count(self.query_id)?;
        let log_lines = LogLinesMessage(self.log_lines.unwrap_or_default());
        Ok(match kind {
            "QueryUpdated" => StateModification::QueryUpdated {
                query_id,
                value: required(self.value)?,
                log_lines,
                journal: self.journal,
            },
            "QueryFailed" => StateModification::QueryFailed {
                query_id,
                error_message: required(self.error_message)?,
                log_lines,
                journal: self.journal,
                error_data: self.error_data,
            },
            "QueryRemoved" => StateModification::QueryRemoved { query_id },
            _ => return Err(RemoteError::protocol("unknown state modification")),
        })
    }
}

impl<'de> Deserialize<'de> for StateModification {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_map(Modified::default())
    }
}

impl<'de> Visitor<'de> for Modified {
    type Value = StateModification;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a state modification")
    }

    fn visit_map<A: MapAccess<'de>>(
        mut self,
        mut fields: A,
    ) -> Result<StateModification, A::Error> {
        while let Some(key) = fields.next_key_seed(Name::field(Self::KEYS))? {
            match key {
                Some("type") => self.kind = fields.next_value_seed(Self::KINDS)?,
                Some("queryId") => self.query_id = fields.next_value()?,
                Some("value") => {
                    self.value = Some(Box::from(fields.next_value::<&Raw>()?.get()));
                }
                Some("logLines") => self.log_lines = fields.next_value()?,
                Some("errorMessage") => self.error_message = fields.next_value()?,
                Some("errorData") => {
                    let mut reading = Decoder::default();
                    self.error_data = Some(fields.next_value_seed(Seed::new(&mut reading))?);
                }
                Some("journal") => self.journal = fields.next_value()?,
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        self.modification().map_err(de::Error::custom)
    }
}

#[derive(Default)]
struct Frame {
    kind: Option<&'static str>,
    modifications: Option<Vec<StateModification>>,
    start_version: Option<StateVersion>,
    end_version: Option<StateVersion>,
    server_ts: Option<i64>,
    chunk: Option<String>,
    part_number: Option<i64>,
    total_parts: Option<i64>,
    transition_id: Option<String>,
    request_id: Option<i64>,
    success: Option<bool>,
    result: Option<Returned>,
    error_data: Option<Value>,
    ts: Option<Timestamp>,
    log_lines: Option<Vec<String>>,
    error: Option<String>,
    base_version: Option<i64>,
    auth_update_attempted: Option<bool>,
}

impl Frame {
    const KEYS: &[&str] = &[
        "type",
        "modifications",
        "startVersion",
        "endVersion",
        "clientClockSkew",
        "serverTs",
        "chunk",
        "partNumber",
        "totalParts",
        "transitionId",
        "requestId",
        "success",
        "result",
        "errorData",
        "ts",
        "logLines",
        "error",
        "baseVersion",
        "authUpdateAttempted",
    ];

    const KINDS: Name = Name {
        known: &[
            "Transition",
            "TransitionChunk",
            "MutationResponse",
            "ActionResponse",
            "AuthError",
            "FatalError",
            "Ping",
        ],
        unknown: Some("unknown sync message type"),
    };

    fn outcome(
        success: Option<bool>,
        result: Option<Returned>,
        data: Option<Value>,
    ) -> RemoteResult<FunctionResult> {
        let success = required(success)?;
        let result = required(result)?;
        if success {
            return Ok(FunctionResult::Value(result));
        }
        let Value::String(message) = result.value()? else {
            return Err(RemoteError::protocol(
                "a sync message field is not a string",
            ));
        };
        Ok(match data {
            Some(data) => FunctionResult::ConvexError(ConvexError { message, data }),
            None => FunctionResult::ErrorMessage(message),
        })
    }

    fn message(self) -> RemoteResult<ServerMessage> {
        let log_lines = LogLinesMessage(self.log_lines.unwrap_or_default());
        Ok(match required(self.kind)? {
            "Transition" => {
                let start_version = required(self.start_version)?;
                let end_version = required(self.end_version)?;
                let modifications = required(self.modifications)?;
                if let Some(ts) = self.server_ts {
                    let ts = u64::try_from(ts)
                        .map_err(|_| RemoteError::protocol("serverTs is negative"))?;
                    Timestamp::decode(ts)?;
                }
                ServerMessage::Transition {
                    start_version,
                    end_version,
                    modifications,
                }
            }
            "TransitionChunk" => ServerMessage::TransitionChunk {
                chunk: required(self.chunk)?,
                part_number: count(self.part_number)?,
                total_parts: count(self.total_parts)?,
                transition_id: required(self.transition_id)?,
            },
            "MutationResponse" => ServerMessage::MutationResponse {
                request_id: count(self.request_id)?,
                result: Self::outcome(self.success, self.result, self.error_data)?,
                ts: self.ts,
                log_lines,
            },
            "ActionResponse" => ServerMessage::ActionResponse {
                request_id: count(self.request_id)?,
                result: Self::outcome(self.success, self.result, self.error_data)?,
                log_lines,
            },
            "AuthError" => ServerMessage::AuthError {
                error_message: required(self.error)?,
                base_version: self
                    .base_version
                    .map(|base| count(Some(base)))
                    .transpose()?,
                auth_update_attempted: self.auth_update_attempted,
            },
            "FatalError" => ServerMessage::FatalError {
                error_message: required(self.error)?,
            },
            "Ping" => ServerMessage::Ping,
            _ => return Err(RemoteError::protocol("unknown sync message type")),
        })
    }
}

impl<'de> Visitor<'de> for Frame {
    type Value = Self;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a sync message")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut fields: A) -> Result<Self, A::Error> {
        while let Some(key) = fields.next_key_seed(Name::field(Self::KEYS))? {
            match key {
                Some("type") => self.kind = fields.next_value_seed(Self::KINDS)?,
                Some("modifications") => self.modifications = fields.next_value()?,
                Some("startVersion") => self.start_version = fields.next_value()?,
                Some("endVersion") => self.end_version = fields.next_value()?,
                Some("clientClockSkew") => {
                    fields.next_value::<Option<i64>>()?;
                }
                Some("serverTs") => self.server_ts = fields.next_value()?,
                Some("chunk") => self.chunk = fields.next_value()?,
                Some("partNumber") => self.part_number = fields.next_value()?,
                Some("totalParts") => self.total_parts = fields.next_value()?,
                Some("transitionId") => self.transition_id = fields.next_value()?,
                Some("requestId") => self.request_id = fields.next_value()?,
                Some("success") => self.success = fields.next_value()?,
                Some("result") => {
                    let text = fields.next_value::<&Raw>()?;
                    self.result = Some(Returned::read(text.get()).map_err(de::Error::custom)?);
                }
                Some("errorData") => {
                    let mut reading = Decoder::default();
                    self.error_data = Some(fields.next_value_seed(Seed::new(&mut reading))?);
                }
                Some("ts") => self.ts = fields.next_value()?,
                Some("logLines") => self.log_lines = fields.next_value()?,
                Some("error") => self.error = fields.next_value()?,
                Some("baseVersion") => self.base_version = fields.next_value()?,
                Some("authUpdateAttempted") => self.auth_update_attempted = fields.next_value()?,
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(self)
    }
}

impl ServerMessage {
    fn decode(raw: &str) -> RemoteResult<Self> {
        let mut reader = serde_json::Deserializer::from_str(raw);
        let frame = (&mut reader)
            .deserialize_map(Frame::default())
            .map_err(|error| RemoteError::protocol(&error.to_string()))?;
        reader
            .end()
            .map_err(|_| RemoteError::protocol("a sync message runs past its object"))?;
        frame.message()
    }

    const fn name(&self) -> &'static str {
        match self {
            Self::Transition { .. } => "Transition",
            Self::TransitionChunk { .. } => "TransitionChunk",
            Self::MutationResponse { .. } => "MutationResponse",
            Self::ActionResponse { .. } => "ActionResponse",
            Self::AuthError { .. } => "AuthError",
            Self::FatalError { .. } => "FatalError",
            Self::Ping => "Ping",
        }
    }
}

#[derive(Debug)]
struct Assembly {
    assembled: String,
    parts: u32,
    total_parts: u32,
    transition_id: String,
}

/// docs/spec/sync/link.yaml, Chunked
#[derive(Debug, Default)]
pub(crate) struct TransitionChunkDecoder {
    pending: Option<Assembly>,
}

impl TransitionChunkDecoder {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) {
        self.pending = None;
    }

    pub(crate) fn accept(&mut self, raw: &str) -> RemoteResult<Option<ServerMessage>> {
        let pending = self.pending.take();
        let (chunk, part_number, total_parts, transition_id) = match ServerMessage::decode(raw)? {
            ServerMessage::TransitionChunk {
                chunk,
                part_number,
                total_parts,
                transition_id,
            } => (chunk, part_number, total_parts, transition_id),
            other => return Ok(Some(other)),
        };
        let next_part = pending.as_ref().map_or_default(|pending| pending.parts);
        let continues = pending.as_ref().is_none_or(|pending| {
            pending.total_parts == total_parts && pending.transition_id == transition_id
        });
        if total_parts == 0 || part_number >= total_parts || part_number != next_part || !continues
        {
            return Err(RemoteError::Protocol(format!(
                "websocket received an invalid TransitionChunk: part {part_number} of \
                 {total_parts}, expected part {next_part}"
            )));
        }
        let assembly = match pending {
            Some(mut pending) => {
                pending.assembled.push_str(&chunk);
                pending.parts += 1;
                pending
            }
            None => Assembly {
                assembled: chunk,
                parts: 1,
                total_parts,
                transition_id,
            },
        };
        if assembly.parts < total_parts {
            self.pending = Some(assembly);
            return Ok(None);
        }
        match ServerMessage::decode(&assembly.assembled)? {
            message @ ServerMessage::Transition { .. } => Ok(Some(message)),
            other => Err(RemoteError::Protocol(format!(
                "expected Transition after assembling chunks, got {}",
                other.name()
            ))),
        }
    }
}
