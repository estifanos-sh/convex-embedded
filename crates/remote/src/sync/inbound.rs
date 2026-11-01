use std::collections::BTreeMap;

use storage::json::{Json as JsonValue, Raw};

use super::{
    result::FunctionResult,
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
        value: Value,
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

/// The fields of one JSON object, taken out as they are decoded, each read from its own text: a
/// function's value straight into a [`Value`], never through a JSON tree.
struct Fields<'a>(BTreeMap<String, &'a Raw>);

impl<'a> Fields<'a> {
    fn open(text: &'a str) -> RemoteResult<Self> {
        storage::json::object(text)
            .map(Self)
            .map_err(|_| RemoteError::protocol("a sync message part is not an object"))
    }

    /// A field that may be absent or `null`.
    fn optional(&mut self, key: &str) -> Option<&'a Raw> {
        self.0.remove(key).filter(|value| value.get() != "null")
    }

    fn required(&mut self, key: &str) -> RemoteResult<&'a Raw> {
        self.0
            .remove(key)
            .ok_or_else(|| RemoteError::protocol("a sync message lacks a required field"))
    }

    /// A small field's JSON.
    fn json(raw: &Raw) -> RemoteResult<JsonValue> {
        storage::json::read(raw.get()).map_err(|error| RemoteError::protocol(&error.to_string()))
    }

    fn value(raw: &Raw) -> RemoteResult<Value> {
        storage::json::value(raw.get()).map_err(|error| RemoteError::protocol(&error.to_string()))
    }

    fn text(raw: &Raw) -> RemoteResult<String> {
        match Self::json(raw)? {
            JsonValue::String(text) => Ok(text),
            _ => Err(RemoteError::protocol(
                "a sync message field is not a string",
            )),
        }
    }

    fn string(&mut self, key: &str) -> RemoteResult<String> {
        Self::text(self.required(key)?)
    }

    fn integer(raw: &Raw) -> RemoteResult<i64> {
        Self::json(raw)?
            .as_i64()
            .ok_or_else(|| RemoteError::protocol("a sync message field is not an integer"))
    }

    fn boolean(raw: &Raw, what: &str) -> RemoteResult<bool> {
        Self::json(raw)?
            .as_bool()
            .ok_or_else(|| RemoteError::protocol(what))
    }

    fn u32(&mut self, key: &str) -> RemoteResult<u32> {
        u32::try_from(Self::integer(self.required(key)?)?)
            .map_err(|_| RemoteError::protocol("a sync message field is out of range"))
    }

    fn optional_u32(&mut self, key: &str) -> RemoteResult<Option<u32>> {
        self.optional(key)
            .map(|value| {
                u32::try_from(Self::integer(value)?)
                    .map_err(|_| RemoteError::protocol("a sync message field is out of range"))
            })
            .transpose()
    }

    fn optional_i64(&mut self, key: &str) -> RemoteResult<Option<i64>> {
        self.optional(key).map(Self::integer).transpose()
    }

    fn optional_timestamp(&mut self, key: &str) -> RemoteResult<Option<Timestamp>> {
        match self.optional(key).map(Self::json).transpose()? {
            None => Ok(None),
            Some(JsonValue::String(text)) => Timestamp::unencode(&text).map(Some),
            Some(_) => Err(RemoteError::protocol("a timestamp is not a string")),
        }
    }

    fn version(&mut self, key: &str) -> RemoteResult<StateVersion> {
        let mut version = Fields::open(self.required(key)?.get())?;
        Ok(StateVersion {
            query_set: version.u32("querySet")?,
            identity: version.u32("identity")?,
            ts: Timestamp::unencode(&version.string("ts")?)?,
        })
    }

    /// A function's outcome as a response spells it: a value on success, else the message and,
    /// for an application error, its data.
    fn outcome(&mut self) -> RemoteResult<FunctionResult> {
        let success = Self::boolean(self.required("success")?, "success is not a boolean")?;
        if success {
            return Ok(FunctionResult::Value(Self::value(
                self.required("result")?,
            )?));
        }
        let message = self.string("result")?;
        Ok(match self.0.remove("errorData") {
            Some(data) => FunctionResult::ConvexError(ConvexError {
                message,
                data: Self::value(data)?,
            }),
            None => FunctionResult::ErrorMessage(message),
        })
    }

    fn log_lines(&mut self) -> RemoteResult<LogLinesMessage> {
        let Some(raw) = self.optional("logLines").filter(|raw| raw.get() != "[]") else {
            return Ok(LogLinesMessage::default());
        };
        let lines = storage::json::array(raw.get())
            .map_err(|_| RemoteError::protocol("logLines is not an array"))?;
        lines
            .into_iter()
            .map(Self::text)
            .collect::<RemoteResult<_>>()
            .map(LogLinesMessage)
    }

    fn modification(raw: &Raw) -> RemoteResult<StateModification> {
        let mut fields = Fields::open(raw.get())?;
        let kind = fields.string("type")?;
        let query_id = fields.u32("queryId")?;
        Ok(match kind.as_str() {
            "QueryUpdated" => StateModification::QueryUpdated {
                query_id,
                value: Self::value(fields.required("value")?)?,
                log_lines: fields.log_lines()?,
                journal: None,
            },
            "QueryFailed" => StateModification::QueryFailed {
                query_id,
                error_message: fields.string("errorMessage")?,
                log_lines: fields.log_lines()?,
                journal: None,
                error_data: fields.0.remove("errorData").map(Self::value).transpose()?,
            },
            "QueryRemoved" => StateModification::QueryRemoved { query_id },
            _ => return Err(RemoteError::protocol("unknown state modification")),
        })
    }
}

impl ServerMessage {
    /// One text frame from the sync endpoint.
    pub fn decode(raw: &str) -> RemoteResult<Self> {
        let mut fields = Fields::open(raw)?;
        let kind = fields.string("type")?;
        Ok(match kind.as_str() {
            "Transition" => {
                let modifications =
                    storage::json::array(fields.required("modifications")?.get())
                        .map_err(|_| RemoteError::protocol("modifications is not an array"))?;
                Self::Transition {
                    start_version: fields.version("startVersion")?,
                    end_version: fields.version("endVersion")?,
                    modifications: modifications
                        .into_iter()
                        .map(Fields::modification)
                        .collect::<RemoteResult<_>>()?,
                    client_clock_skew: fields.optional_i64("clientClockSkew")?,
                    server_ts: fields
                        .optional_i64("serverTs")?
                        .map(|ts| {
                            u64::try_from(ts)
                                .map_err(|_| RemoteError::protocol("serverTs is negative"))
                                .and_then(Timestamp::decode)
                        })
                        .transpose()?,
                }
            }
            "TransitionChunk" => Self::TransitionChunk {
                chunk: fields.string("chunk")?,
                part_number: fields.u32("partNumber")?,
                total_parts: fields.u32("totalParts")?,
                transition_id: fields.string("transitionId")?,
            },
            "MutationResponse" => Self::MutationResponse {
                request_id: fields.u32("requestId")?,
                result: fields.outcome()?,
                ts: fields.optional_timestamp("ts")?,
                log_lines: fields.log_lines()?,
            },
            "ActionResponse" => Self::ActionResponse {
                request_id: fields.u32("requestId")?,
                result: fields.outcome()?,
                log_lines: fields.log_lines()?,
            },
            "AuthError" => Self::AuthError {
                error_message: fields.string("error")?,
                base_version: fields.optional_u32("baseVersion")?,
                auth_update_attempted: fields
                    .optional("authUpdateAttempted")
                    .map(|value| Fields::boolean(value, "authUpdateAttempted is not a boolean"))
                    .transpose()?,
            },
            "FatalError" => Self::FatalError {
                error_message: fields.string("error")?,
            },
            "Ping" => Self::Ping,
            _ => return Err(RemoteError::protocol("unknown sync message type")),
        })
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
