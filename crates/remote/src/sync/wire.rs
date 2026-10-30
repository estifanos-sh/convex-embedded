use std::{fmt, str::FromStr, sync::Arc};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use uuid::Uuid;

use crate::{RemoteError, RemoteResult};

pub type QueryId = u32;
pub type QuerySetVersion = u32;
pub type IdentityVersion = u32;
pub type SessionRequestSeqNumber = u32;

/// A deployment commit timestamp: nanoseconds since the epoch, never past `i64::MAX`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

impl Timestamp {
    pub const MIN: Self = Self(0);
    pub const MAX: Self = Self(i64::MAX.unsigned_abs());

    pub fn decode(nanos: u64) -> RemoteResult<Self> {
        (nanos <= Self::MAX.0)
            .then_some(Self(nanos))
            .ok_or_else(|| RemoteError::protocol("timestamp past i64::MAX"))
    }

    /// The wire spelling of a `u64` JavaScript cannot hold as a number: its eight little-endian
    /// bytes in base64.
    pub(crate) fn encode(self) -> String {
        STANDARD.encode(self.0.to_le_bytes())
    }

    pub(crate) fn unencode(text: &str) -> RemoteResult<Self> {
        let bytes = STANDARD
            .decode(text)
            .ok()
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .ok_or_else(|| RemoteError::protocol("a timestamp must be eight base64 bytes"))?;
        Self::decode(u64::from_le_bytes(bytes))
    }
}

impl From<Timestamp> for u64 {
    fn from(ts: Timestamp) -> Self {
        ts.0
    }
}

/// The session state a transition moves between: the query set, the identity, and the snapshot.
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

/// A function's argument array, encoded once as the JSON the wire carries and shared by every
/// message that resends it. Arguments that differ from many others in one plain string (a page's
/// watch, by its page id) are that string spliced between a head and a tail the others share, so
/// each keeps its own string alone; the text is the same either way, and it alone orders them.
#[derive(Clone)]
pub struct SerializedArgs {
    head: Arc<str>,
    splice: Option<(Arc<str>, Arc<str>)>,
}

impl SerializedArgs {
    pub(crate) fn new(json: String) -> Self {
        Self {
            head: json.into(),
            splice: None,
        }
    }

    /// `head`, then `middle`, then `tail`.
    pub(crate) fn spliced(head: &Arc<str>, middle: &Arc<str>, tail: &Arc<str>) -> Self {
        Self {
            head: Arc::clone(head),
            splice: Some((Arc::clone(middle), Arc::clone(tail))),
        }
    }

    fn parts(&self) -> impl Iterator<Item = &str> {
        let (middle, tail) = self
            .splice
            .as_ref()
            .map_or(("", ""), |(middle, tail)| (&**middle, &**tail));
        [&*self.head, middle, tail].into_iter()
    }

    pub(crate) fn len(&self) -> usize {
        self.parts().map(str::len).sum()
    }

    pub(crate) fn write(&self, out: &mut String) {
        self.parts().for_each(|part| out.push_str(part));
    }
}

impl PartialEq for SerializedArgs {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for SerializedArgs {}

impl PartialOrd for SerializedArgs {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SerializedArgs {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (&self.splice, &other.splice) {
            (None, None) => self.head.cmp(&other.head),
            (Some((middle, tail)), Some((other_middle, other_tail)))
                if Arc::ptr_eq(&self.head, &other.head) && Arc::ptr_eq(tail, other_tail) =>
            {
                middle
                    .bytes()
                    .chain(tail.bytes())
                    .cmp(other_middle.bytes().chain(tail.bytes()))
            }
            _ => self
                .parts()
                .flat_map(str::bytes)
                .cmp(other.parts().flat_map(str::bytes)),
        }
    }
}

/// The raw JSON, unescaped, so a reader can search it for the text it carries.
impl fmt::Debug for SerializedArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SerializedArgs(")?;
        self.parts().try_for_each(|part| f.write_str(part))?;
        f.write_str(")")
    }
}

/// A function path as written, `module:function`, checked against the deployment's grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UdfPath(String);

impl UdfPath {
    #[must_use]
    pub fn get(&self) -> &str {
        &self.0
    }

    /// The path the deployment resolves: the module with its `.js` extension and the function
    /// named, `default` when omitted. Two spellings of one function share it.
    #[must_use]
    pub fn canonical(&self) -> String {
        let (module, function) = self.0.rsplit_once(':').unwrap_or((&self.0, "default"));
        let named = module
            .rsplit('/')
            .next()
            .and_then(|last| last.rsplit_once('.'))
            .is_some_and(|(stem, extension)| !stem.is_empty() && extension == "js");
        let extension = if named { "" } else { ".js" };
        format!("{module}{extension}:{function}")
    }

    fn identifier(name: &str) -> bool {
        let mut chars = name.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
            && name.len() <= 64
    }

    /// A relative module path whose components are plain names, with no extension but `.js`.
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
            Ok(Self(path.to_owned()))
        } else {
            Err(RemoteError::InvalidConfig(format!(
                "invalid function path: {path}"
            )))
        }
    }
}

impl fmt::Display for UdfPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AuthenticationToken {
    /// A JWT the application's identity provider issued.
    User(String),
    /// Logged out.
    #[default]
    None,
}

/// A function's console output. The driver never reads it, so a decoded message carries none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogLinesMessage(pub Vec<String>);
