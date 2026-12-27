//! docs/spec/sync/link.yaml, Written

use std::{fmt, str::FromStr, sync::Arc};

use uuid::Uuid;

use super::{IdentityVersion, QueryId, QuerySetVersion, SessionRequestSeqNumber, Timestamp};
use crate::{RemoteError, RemoteResult};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SessionId(Uuid);

impl SessionId {
    #[must_use]
    pub const fn new(uuid: Uuid) -> Self {
        Self(uuid)
    }

    #[must_use]
    pub const fn get(&self) -> &Uuid {
        &self.0
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SerializedArgs(Arc<str>);

impl SerializedArgs {
    pub(crate) fn new(json: String) -> Self {
        Self(json.into())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn write(&self, out: &mut String) {
        out.push_str(&self.0);
    }

    pub(super) fn get(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SerializedArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SerializedArgs({})", self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UdfPath(Arc<str>);

impl UdfPath {
    #[must_use]
    pub fn get(&self) -> &str {
        &self.0
    }

    /// docs/spec/sync/link.yaml, Written
    #[must_use]
    pub fn canonical(&self) -> Self {
        let (module, function) = self.0.rsplit_once(':').unwrap_or((&*self.0, "default"));
        let named = module
            .rsplit('/')
            .next()
            .and_then(|last| last.rsplit_once('.'))
            .is_some_and(|(stem, extension)| !stem.is_empty() && extension == "js");
        if named && self.0.contains(':') {
            return self.clone();
        }
        let extension = if named { "" } else { ".js" };
        Self(format!("{module}{extension}:{function}").into())
    }

    fn identifier(name: &str) -> bool {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            && name.len() <= 64
    }

    fn module(module: &str) -> bool {
        let last = module.rsplit('/').next().unwrap_or_default();
        module.split('/').all(|component| {
            !matches!(component, "" | "." | "..")
                && component
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        }) && last
            .rsplit_once('.')
            .is_none_or(|(stem, extension)| stem.is_empty() || extension == "js")
    }
}

impl FromStr for UdfPath {
    type Err = RemoteError;

    fn from_str(path: &str) -> RemoteResult<Self> {
        let (module, function) = match path.rsplit_once(':') {
            Some((module, function)) => (module, Some(function)),
            None => (path, None),
        };
        if Self::module(module) && function.is_none_or(Self::identifier) {
            Ok(Self(path.into()))
        } else {
            Err(RemoteError::InvalidConfig(format!(
                "invalid function path: {path}"
            )))
        }
    }
}

impl std::borrow::Borrow<str> for UdfPath {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for UdfPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// docs/spec/sync/link.yaml, Chains
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AuthenticationToken {
    User(String),
    #[default]
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub query_id: QueryId,
    pub udf_path: UdfPath,
    pub args: SerializedArgs,
    /// docs/spec/queries/pagination.yaml, Journal
    pub journal: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuerySetModification {
    Add(Query),
    Remove { query_id: QueryId },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientMessage {
    Connect {
        session_id: SessionId,
        connection_count: u32,
        last_close_reason: String,
        max_observed_timestamp: Option<Timestamp>,
        client_ts: Option<u64>,
    },
    ModifyQuerySet {
        base_version: QuerySetVersion,
        new_version: QuerySetVersion,
        modifications: Vec<QuerySetModification>,
    },
    Mutation {
        request_id: SessionRequestSeqNumber,
        udf_path: UdfPath,
        args: SerializedArgs,
    },
    Action {
        request_id: SessionRequestSeqNumber,
        udf_path: UdfPath,
        args: SerializedArgs,
    },
    Authenticate {
        base_version: IdentityVersion,
        token: AuthenticationToken,
    },
}

impl ClientMessage {
    /// docs/spec/sync/link.yaml, Written
    #[must_use]
    pub fn encode(&self) -> String {
        let mut out = String::with_capacity(self.reserve());
        match self {
            Self::Connect {
                session_id,
                connection_count,
                last_close_reason,
                max_observed_timestamp,
                client_ts,
            } => {
                out.push_str(r#"{"type":"Connect","sessionId":"#);
                let mut id = Uuid::encode_buffer();
                Self::string(
                    &mut out,
                    session_id.get().hyphenated().encode_lower(&mut id),
                );
                Self::number(
                    &mut out,
                    r#","connectionCount":"#,
                    (*connection_count).into(),
                );
                out.push_str(r#","lastCloseReason":"#);
                Self::string(&mut out, last_close_reason);
                if let Some(ts) = max_observed_timestamp {
                    out.push_str(r#","maxObservedTimestamp":"#);
                    Self::string(&mut out, &ts.encode());
                }
                if let Some(ts) = client_ts {
                    let ts = (*ts).min(i64::MAX.unsigned_abs());
                    Self::number(&mut out, r#","clientTs":"#, ts);
                }
            }
            Self::ModifyQuerySet {
                base_version,
                new_version,
                modifications,
            } => {
                out.push_str(r#"{"type":"ModifyQuerySet""#);
                Self::number(&mut out, r#","baseVersion":"#, (*base_version).into());
                Self::number(&mut out, r#","newVersion":"#, (*new_version).into());
                out.push_str(r#","modifications":["#);
                for (index, modification) in modifications.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    Self::modification(&mut out, modification);
                }
                out.push(']');
            }
            Self::Mutation {
                request_id,
                udf_path,
                args,
            } => Self::request(&mut out, "Mutation", *request_id, udf_path, args),
            Self::Action {
                request_id,
                udf_path,
                args,
            } => Self::request(&mut out, "Action", *request_id, udf_path, args),
            Self::Authenticate {
                base_version,
                token,
            } => {
                out.push_str(r#"{"type":"Authenticate""#);
                Self::number(&mut out, r#","baseVersion":"#, (*base_version).into());
                match token {
                    AuthenticationToken::User(value) => {
                        out.push_str(r#","tokenType":"User","value":"#);
                        Self::string(&mut out, value);
                    }
                    AuthenticationToken::None => out.push_str(r#","tokenType":"None""#),
                }
            }
        }
        out.push('}');
        out
    }

    /// docs/spec/sync/link.yaml, Written
    fn reserve(&self) -> usize {
        const FIXED: usize = 128;
        FIXED
            + match self {
                Self::Connect {
                    last_close_reason, ..
                } => last_close_reason.len(),
                Self::ModifyQuerySet { modifications, .. } => modifications
                    .iter()
                    .map(|modification| match modification {
                        QuerySetModification::Add(query) => {
                            FIXED
                                + query.udf_path.get().len()
                                + query.args.len()
                                + query.journal.as_ref().map_or_default(String::len)
                        }
                        QuerySetModification::Remove { .. } => FIXED,
                    })
                    .sum(),
                Self::Mutation { udf_path, args, .. } | Self::Action { udf_path, args, .. } => {
                    udf_path.get().len() + args.len()
                }
                Self::Authenticate { token, .. } => match token {
                    AuthenticationToken::User(value) => value.len(),
                    AuthenticationToken::None => 0,
                },
            }
    }

    fn modification(out: &mut String, modification: &QuerySetModification) {
        match modification {
            QuerySetModification::Add(query) => {
                Self::number(out, r#"{"type":"Add","queryId":"#, query.query_id.into());
                out.push_str(r#","udfPath":"#);
                Self::string(out, query.udf_path.get());
                out.push_str(r#","args":"#);
                query.args.write(out);
                if let Some(journal) = &query.journal {
                    out.push_str(r#","journal":"#);
                    Self::string(out, journal);
                }
            }
            QuerySetModification::Remove { query_id } => {
                Self::number(out, r#"{"type":"Remove","queryId":"#, (*query_id).into());
            }
        }
        out.push('}');
    }

    fn request(
        out: &mut String,
        kind: &str,
        request_id: SessionRequestSeqNumber,
        udf_path: &UdfPath,
        args: &SerializedArgs,
    ) {
        out.push_str(r#"{"type":""#);
        out.push_str(kind);
        Self::number(out, r#"","requestId":"#, request_id.into());
        out.push_str(r#","udfPath":"#);
        Self::string(out, udf_path.get());
        out.push_str(r#","args":"#);
        args.write(out);
    }

    fn string(out: &mut String, text: &str) {
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if u32::from(c) < 0x20 => {
                    out.push_str("\\u00");
                    value::Hex::push(out, c as u8);
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    fn number(out: &mut String, key: &str, mut value: u64) {
        out.push_str(key);
        let mut digits = [0_u8; 20];
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        out.extend(digits[start..].iter().map(|digit| char::from(*digit)));
    }
}
