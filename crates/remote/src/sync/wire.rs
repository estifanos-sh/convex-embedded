use std::{fmt, str::FromStr, sync::Arc};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use uuid::Uuid;

use crate::{RemoteError, RemoteResult};

pub type QueryId = u32;
pub type QuerySetVersion = u32;
pub type IdentityVersion = u32;
pub type SessionRequestSeqNumber = u32;

/// docs/spec/sync/link.yaml, Decoded
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

impl Timestamp {
    pub const MIN: Self = Self(0);
    pub const MAX: Self = Self(i64::MAX.unsigned_abs());

    pub(crate) fn nanos(self) -> i64 {
        self.0.cast_signed()
    }

    pub fn decode(nanos: u64) -> RemoteResult<Self> {
        (nanos <= Self::MAX.0)
            .then_some(Self(nanos))
            .ok_or_else(|| RemoteError::protocol("timestamp past i64::MAX"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn encode(self) -> String {
        STANDARD.encode(self.0.to_le_bytes())
    }

    pub(crate) fn unencode(text: &str) -> RemoteResult<Self> {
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
        ts.0.cast_signed()
    }
}

/// docs/spec/sync/link.yaml, Chains
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StateVersion {
    pub query_set: QuerySetVersion,
    pub identity: IdentityVersion,
    pub ts: Timestamp,
}

impl StateVersion {
    #[must_use]
    pub const fn initial() -> Self {
        Self {
            query_set: 0,
            identity: 0,
            ts: Timestamp::MIN,
        }
    }
}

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

/// docs/spec/sync/link.yaml, Written
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SerializedArgs(Arc<str>);

impl SerializedArgs {
    pub(crate) fn new(json: String) -> Self {
        Self(json.into())
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }

    pub(crate) fn write(&self, out: &mut String) {
        out.push_str(&self.0);
    }
}

/// docs/spec/sync/link.yaml, Written
impl fmt::Debug for SerializedArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SerializedArgs({})", self.0)
    }
}

/// docs/spec/sync/link.yaml, Written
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

    /// docs/spec/sync/link.yaml, Written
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AuthenticationToken {
    /// docs/spec/sync/link.yaml, Chains
    User(String),
    /// docs/spec/sync/link.yaml, Chains
    #[default]
    None,
}

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogLinesMessage(pub Vec<String>);
