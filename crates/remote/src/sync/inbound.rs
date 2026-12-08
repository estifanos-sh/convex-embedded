use std::fmt;

use serde::de::{self, Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};
use storage::json::{Raw, Reading, Seed};

use super::{
    result::{FunctionResult, Returned},
    value::{ConvexError, Value},
    wire::{
        IdentityVersion, LogLinesMessage, QueryId, SessionRequestSeqNumber, StateVersion, Timestamp,
    },
};
use crate::{RemoteError, RemoteResult};

#[derive(Clone, Debug, PartialEq)]
pub enum StateModification {
    QueryUpdated {
        query_id: QueryId,
        value: Returned,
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

/// The messages a deployment sends.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerMessage {
    Transition {
        start_version: StateVersion,
        end_version: StateVersion,
        modifications: Vec<StateModification>,
        client_clock_skew: Option<i64>,
        server_ts: Option<Timestamp>,
    },
    /// One part of a `Transition` too large for one frame; the transport reassembles it.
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

/// A key of an object whose fields are `known`, as the name it is among them; `None` for any other.
struct Key(&'static [&'static str]);

impl<'de> DeserializeSeed<'de> for Key {
    type Value = Option<&'static str>;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Key {
    type Value = Option<&'static str>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a field name")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        Ok(self.0.iter().copied().find(|known| *known == name))
    }
}

/// An error's data, read by [`Seed`] straight from its text.
struct Settled(Value);

impl<'de> Deserialize<'de> for Settled {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        let mut reading = Reading::default();
        let value = Seed::new(&mut reading).deserialize(reader)?;
        #[cfg(feature = "counters")]
        super::CROSSINGS.transcode(storage::json::size(&value));
        Ok(Self(value))
    }
}

/// A message's or a modification's type, one of `known`, read in place: any other is `unknown`.
struct Kind {
    known: &'static [&'static str],
    unknown: &'static str,
}

impl<'de> DeserializeSeed<'de> for Kind {
    type Value = &'static str;

    fn deserialize<D: Deserializer<'de>>(self, reader: D) -> Result<Self::Value, D::Error> {
        reader.deserialize_str(self)
    }
}

impl Visitor<'_> for Kind {
    type Value = &'static str;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a type")
    }

    fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
        self.known
            .iter()
            .copied()
            .find(|known| *known == name)
            .ok_or_else(|| E::custom(self.unknown))
    }
}

/// A timestamp read from its wire spelling in place.
struct Stamp(Timestamp);

impl<'de> Deserialize<'de> for Stamp {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_str(StampVisitor)
    }
}

struct StampVisitor;

impl Visitor<'_> for StampVisitor {
    type Value = Stamp;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a timestamp")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Stamp, E> {
        Timestamp::unencode(text).map(Stamp).map_err(E::custom)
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

struct Version(StateVersion);

impl<'de> Deserialize<'de> for Version {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_map(Versioned::default())
    }
}

#[derive(Default)]
struct Versioned {
    query_set: Option<i64>,
    identity: Option<i64>,
    ts: Option<Stamp>,
}

impl<'de> Visitor<'de> for Versioned {
    type Value = Version;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a state version")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut fields: A) -> Result<Version, A::Error> {
        while let Some(key) = fields.next_key_seed(Key(&["querySet", "identity", "ts"]))? {
            match key {
                Some("querySet") => self.query_set = fields.next_value()?,
                Some("identity") => self.identity = fields.next_value()?,
                Some("ts") => self.ts = fields.next_value()?,
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        self.version().map(Version).map_err(de::Error::custom)
    }
}

impl Versioned {
    fn version(self) -> RemoteResult<StateVersion> {
        Ok(StateVersion {
            query_set: count(self.query_set)?,
            identity: count(self.identity)?,
            ts: required(self.ts)?.0,
        })
    }
}

struct Modification(StateModification);

impl<'de> Deserialize<'de> for Modification {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_map(Modified::default())
    }
}

#[derive(Default)]
struct Modified {
    kind: Option<&'static str>,
    query_id: Option<i64>,
    value: Option<Returned>,
    log_lines: Option<Vec<String>>,
    error_message: Option<String>,
    error_data: Option<Value>,
}

impl Modified {
    const KEYS: &[&str] = &[
        "type",
        "queryId",
        "value",
        "logLines",
        "errorMessage",
        "errorData",
    ];

    const KINDS: Kind = Kind {
        known: &["QueryUpdated", "QueryFailed", "QueryRemoved"],
        unknown: "unknown state modification",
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
                journal: None,
            },
            "QueryFailed" => StateModification::QueryFailed {
                query_id,
                error_message: required(self.error_message)?,
                log_lines,
                journal: None,
                error_data: self.error_data,
            },
            "QueryRemoved" => StateModification::QueryRemoved { query_id },
            _ => return Err(RemoteError::protocol("unknown state modification")),
        })
    }
}

impl<'de> Visitor<'de> for Modified {
    type Value = Modification;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a state modification")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut fields: A) -> Result<Modification, A::Error> {
        while let Some(key) = fields.next_key_seed(Key(Self::KEYS))? {
            match key {
                Some("type") => self.kind = Some(fields.next_value_seed(Self::KINDS)?),
                Some("queryId") => self.query_id = fields.next_value()?,
                Some("value") => {
                    let text = fields.next_value::<&Raw>()?;
                    self.value = Some(Returned::read(text.get()).map_err(de::Error::custom)?);
                }
                Some("logLines") => self.log_lines = fields.next_value()?,
                Some("errorMessage") => self.error_message = fields.next_value()?,
                Some("errorData") => self.error_data = Some(fields.next_value::<Settled>()?.0),
                _ => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        self.modification()
            .map(Modification)
            .map_err(de::Error::custom)
    }
}

/// One frame's fields, each read from its text in the one pass over the frame, whatever order
/// they come in: a function's value kept as its text for its reader ([`Returned`]), an error's
/// data straight into a [`Value`], never through a JSON tree.
#[derive(Default)]
struct Frame {
    kind: Option<&'static str>,
    modifications: Option<Vec<Modification>>,
    start_version: Option<Version>,
    end_version: Option<Version>,
    client_clock_skew: Option<i64>,
    server_ts: Option<i64>,
    chunk: Option<String>,
    part_number: Option<i64>,
    total_parts: Option<i64>,
    transition_id: Option<String>,
    request_id: Option<i64>,
    success: Option<bool>,
    result: Option<Returned>,
    error_data: Option<Value>,
    ts: Option<Stamp>,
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

    const KINDS: Kind = Kind {
        known: &[
            "Transition",
            "TransitionChunk",
            "MutationResponse",
            "ActionResponse",
            "AuthError",
            "FatalError",
            "Ping",
        ],
        unknown: "unknown sync message type",
    };

    /// A function's outcome as a response spells it: a value on success, else the message and,
    /// for an application error, its data.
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
            "Transition" => ServerMessage::Transition {
                start_version: required(self.start_version)?.0,
                end_version: required(self.end_version)?.0,
                modifications: required(self.modifications)?
                    .into_iter()
                    .map(|modification| modification.0)
                    .collect(),
                client_clock_skew: self.client_clock_skew,
                server_ts: self
                    .server_ts
                    .map(|ts| {
                        u64::try_from(ts)
                            .map_err(|_| RemoteError::protocol("serverTs is negative"))
                            .and_then(Timestamp::decode)
                    })
                    .transpose()?,
            },
            "TransitionChunk" => ServerMessage::TransitionChunk {
                chunk: required(self.chunk)?,
                part_number: count(self.part_number)?,
                total_parts: count(self.total_parts)?,
                transition_id: required(self.transition_id)?,
            },
            "MutationResponse" => ServerMessage::MutationResponse {
                request_id: count(self.request_id)?,
                result: Self::outcome(self.success, self.result, self.error_data)?,
                ts: self.ts.map(|ts| ts.0),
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
        while let Some(key) = fields.next_key_seed(Key(Self::KEYS))? {
            match key {
                Some("type") => self.kind = Some(fields.next_value_seed(Self::KINDS)?),
                Some("modifications") => self.modifications = fields.next_value()?,
                Some("startVersion") => self.start_version = fields.next_value()?,
                Some("endVersion") => self.end_version = fields.next_value()?,
                Some("clientClockSkew") => self.client_clock_skew = fields.next_value()?,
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
                Some("errorData") => self.error_data = Some(fields.next_value::<Settled>()?.0),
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
    /// One text frame from the sync endpoint, read in one pass.
    pub fn decode(raw: &str) -> RemoteResult<Self> {
        #[cfg(feature = "counters")]
        super::CROSSINGS.read(raw.len());
        let mut reader = serde_json::Deserializer::from_str(raw);
        let frame = (&mut reader)
            .deserialize_map(Frame::default())
            .map_err(|error| RemoteError::protocol(&error.to_string()))?;
        reader
            .end()
            .map_err(|_| RemoteError::protocol("a sync message runs past its object"))?;
        frame.message()
    }

    /// The message's type as the wire names it.
    #[must_use]
    pub const fn name(&self) -> &'static str {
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
