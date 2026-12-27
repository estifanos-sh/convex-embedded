use rustc_hash::FxHashSet;

use super::mutation::CommitResult;

/// docs/spec/sync/push.yaml, Queued
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Queued {
    pub count: usize,
    pub since: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldRow<'a> {
    pub table: &'a str,
    pub server_document_id: &'a str,
    pub plain_hash: &'a str,
    pub live: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuthoritativeRow {
    pub table: String,
    pub local_document_id: Option<String>,
    pub server_document_id: String,
    pub plain_hash: String,
    pub row: Option<value::Shared>,
    /// docs/spec/fields/lineage.yaml, Packed
    pub pairs: super::Packed,
    pub logical_clock: Option<i64>,
    pub received_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RemoteMember {
    pub table: String,
    pub server_document_id: String,
}

/// docs/spec/sync/pages.yaml, Unreturned
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreturned {
    Scan,
    Unique,
    Both,
}

impl Unreturned {
    #[must_use]
    pub fn decode(mark: &str) -> Option<Self> {
        match mark {
            "scan" => Some(Self::Scan),
            "unique" => Some(Self::Unique),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    #[must_use]
    pub const fn hides(self, empty: bool) -> bool {
        match self {
            Self::Scan | Self::Both => true,
            Self::Unique => empty,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageRow {
    pub member: RemoteMember,
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub print: [u8; 8],
}

impl Fingerprint {
    /// docs/spec/storage/layout.md, Member
    #[must_use]
    #[inline(never)]
    pub fn new(
        table: &[u8],
        id: &[u8],
        plain: &str,
        units: Option<&[u8]>,
        (lineage, refs): (Option<&[u8]>, Option<&[u8]>),
    ) -> Self {
        use value::Tag;
        let mut member = value::Hasher::new(value::Domain::MEMBER);
        let present =
            u8::from(units.is_some()) + u8::from(lineage.is_some()) + u8::from(refs.is_some());
        member.fixed(&[Tag::OBJECT, 4 + present]);
        if let Some(lineage) = lineage {
            Self::spelled(&mut member, b"lineage");
            member.fixed(lineage);
        }
        Self::spelled(&mut member, b"merge");
        member.fixed(&[Tag::ARRAY, 0]);
        Self::spelled(&mut member, b"plainHash");
        member.fixed(&[Tag::STRING]);
        Self::spelled(&mut member, plain.as_bytes());
        if let Some(refs) = refs {
            Self::spelled(&mut member, b"refs");
            member.fixed(refs);
        }
        Self::spelled(&mut member, b"rowId");
        member.fixed(id);
        Self::spelled(&mut member, b"table");
        member.fixed(table);
        if let Some(units) = units {
            Self::spelled(&mut member, b"units");
            member.fixed(units);
        }
        let mut print = [0; 8];
        print.copy_from_slice(&member.finish()[..8]);
        Self { print }
    }

    /// docs/spec/sync/push.yaml, Answered
    #[must_use]
    pub fn wrote(
        sip: &value::Sip,
        id: &str,
        place: Option<usize>,
        row: Option<&value::Object>,
    ) -> Self {
        let mut out = value::Writer::sipping(sip);
        match place {
            Some(place) => {
                out.byte(0);
                out.count(place);
            }
            None => out.str(id),
        }
        match row {
            None => value::Value::Null.write(&mut out),
            Some(row) => {
                let kept =
                    |(name, _): &(&str, &value::Value)| AuthoritativeRow::kept(name, false, &[]);
                value::Value::object(
                    &mut out,
                    row.iter().filter(kept).count(),
                    row.iter().filter(kept),
                );
            }
        }
        Self {
            print: out.sipped(),
        }
    }

    fn spelled(member: &mut value::Hasher, text: &[u8]) {
        Self::count(member, text.len());
        member.fixed(text);
    }

    fn count(member: &mut value::Hasher, count: usize) {
        let mut spelled = [0; 10];
        let mut out = value::Writer::filling(&mut spelled);
        out.count(count);
        let width = out.filled().unwrap_or_default();
        member.fixed(spelled.get(..width).unwrap_or_default());
    }
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePrint {
    pub print: [u8; 8],
    pub table: std::sync::Arc<str>,
    pub id: std::sync::Arc<str>,
    /// docs/spec/sync/pages.yaml, Rewritten
    pub rewritten: bool,
}

/// docs/spec/sync/pages.yaml, Fingerprint
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub table: u32,
    pub record: u32,
}

/// docs/spec/sync/pages.yaml, Fingerprint
pub trait Namer {
    fn name(&mut self, table: &str, id: &std::sync::Arc<str>) -> Name;
    fn rename(&mut self, name: Name);
    fn unname(&mut self, name: Name);
    fn table(&self, name: Name) -> Option<&std::sync::Arc<str>>;
    fn id(&self, name: Name) -> Option<&std::sync::Arc<str>>;

    fn spell(&self, print: [u8; 8], name: Name, rewritten: bool) -> Option<RemotePrint> {
        Some(RemotePrint {
            print,
            table: std::sync::Arc::clone(self.table(name)?),
            id: std::sync::Arc::clone(self.id(name)?),
            rewritten,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuthoritativeApplyResult {
    pub committed: Vec<CommitResult>,
    pub reroots: Vec<RetainedRevision>,
    /// docs/spec/queries/watches.yaml, Paged
    pub disclosed: FxHashSet<super::RowKey>,
    /// docs/spec/sync/keys.yaml, Deleted
    pub deleted: FxHashSet<super::RowKey>,
    /// docs/spec/queries/watches.yaml, `OwnWrites`
    pub kept: Vec<super::RowKey>,
    /// docs/spec/sync/pages.yaml, Applied; docs/spec/sync/peers.yaml, Frame
    pub released: Vec<super::RowKey>,
    /// docs/spec/sync/peers.yaml, Unsigned
    pub framed: Vec<(String, Vec<u32>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedRevision {
    pub table: String,
    pub local_document_id: String,
    pub archived_rev_id: String,
}

/// docs/spec/storage/ids.md, Unnamed; docs/spec/runtime/dispatch.yaml, Localized
#[derive(Debug, Default)]
pub struct Pairs {
    pub filed: Vec<String>,
    pub hosted: Vec<String>,
    /// docs/spec/storage/ids.md, Unnamed
    pub renamed: Option<super::mutation::CommitResult>,
}

impl Pairs {
    /// docs/spec/storage/ids.md, Unnamed
    pub fn moved(&mut self) -> impl Iterator<Item = (String, String)> + use<> {
        (self.renamed.take().into_iter())
            .flat_map(|commit| commit.changed.row_keys().collect::<Vec<_>>())
            .map(|row| (row.table, row.document_id))
    }
}

/// docs/spec/storage/ids.md, Unnamed; docs/spec/runtime/dispatch.yaml, Localized
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paired {
    pub rows: Vec<(String, String)>,
    pub hosted: Vec<String>,
}

impl Paired {
    pub fn join(&mut self, other: Self) {
        self.rows.extend(other.rows);
        self.hosted.extend(other.hosted);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteIdMap {
    pub table: String,
    pub server_document_id: String,
    pub local_document_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteScheduleMap {
    pub local_id: String,
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRevisionMap {
    pub ordinal: usize,
    pub rev_id: String,
}

/// docs/spec/storage/ids.md, Reached
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locus<'a> {
    #[non_exhaustive]
    Hosted(String),
    /// docs/spec/storage/ids.md, First
    #[non_exhaustive]
    Minted {
        id: std::borrow::Cow<'a, str>,
        hosted: Option<String>,
    },
    #[non_exhaustive]
    Unbound(std::borrow::Cow<'a, str>),
}

impl Locus<'_> {
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Hosted(id) => id,
            Self::Minted { id, .. } | Self::Unbound(id) => id,
        }
    }

    #[must_use]
    pub fn into_id(self) -> String {
        match self {
            Self::Hosted(id) => id,
            Self::Minted { id, .. } | Self::Unbound(id) => id.into_owned(),
        }
    }

    #[must_use]
    pub fn into_owned(self) -> Locus<'static> {
        match self {
            Self::Hosted(id) => Locus::Hosted(id),
            Self::Minted { id, hosted } => Locus::Minted {
                id: std::borrow::Cow::Owned(id.into_owned()),
                hosted,
            },
            Self::Unbound(id) => Locus::Unbound(std::borrow::Cow::Owned(id.into_owned())),
        }
    }

    #[must_use]
    pub fn hosted(self) -> Option<String> {
        match self {
            Self::Hosted(hosted)
            | Self::Minted {
                hosted: Some(hosted),
                ..
            } => Some(hosted),
            Self::Minted { hosted: None, .. } | Self::Unbound(_) => None,
        }
    }

    /// docs/spec/storage/ids.md, First
    #[must_use]
    pub fn filed(self) -> Option<String> {
        match self {
            Self::Hosted(id) => Some(id),
            Self::Minted { id, .. } => Some(id.into_owned()),
            Self::Unbound(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RemoteRowTarget<'a> {
    pub table: &'a str,
    pub local_document_id: std::borrow::Cow<'a, str>,
    pub retain: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RemoteSettlementOutcome<'a> {
    Applied {
        ids: Vec<RemoteIdMap>,
        /// docs/spec/mutations/settlement.yaml, Atomic
        dropped: Vec<RemoteRowTarget<'a>>,
        schedules: Vec<RemoteScheduleMap>,
        projections: Vec<AuthoritativeRow>,
        /// docs/spec/mutations/revisions.yaml, Made
        revisions: std::sync::Arc<[RemoteRevisionMap]>,
        /// docs/spec/sync/pages.yaml, Newer
        committed_at: Option<i64>,
    },
    Rejected {
        rejection: Rejection,
        schedules: Vec<String>,
        targets: Vec<RemoteRowTarget<'a>>,
        projections: Vec<AuthoritativeRow>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    LimitExceeded,
}

impl Refusal {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::LimitExceeded => "limitExceeded",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Rejected,
    Inadmissible(Refusal),
    /// docs/spec/sync/reclaim.yaml, Reclaimed
    Reclaimed,
}

impl Rejection {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Rejected => "EMBEDDED_REJECTED",
            Self::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Self::Reclaimed => "EMBEDDED_REPLAY_RECLAIMED",
        }
    }

    /// docs/spec/mutations/settlement.yaml, Receipted
    #[must_use]
    pub fn refused(data: &value::Value) -> Option<String> {
        if let Some(nested) = super::DocumentSize::nested(1 + data.bounds().0) {
            return Some(nested);
        }
        let receipt = value::Object::from([
            (
                "error",
                value::Value::String(Self::Rejected.code().to_owned()),
            ),
            ("data", value::Value::Null),
        ]);
        value::Large::refusal(super::DocumentSize::sized(
            receipt.size() - value::Value::Null.size() + data.size(),
            value::Limits::SHORTEST_ID,
        ))
    }

    /// docs/spec/mutations/settlement.yaml, Receipted
    #[must_use]
    pub fn record(self) -> String {
        match self {
            Self::Inadmissible(refusal) => format!("{}:{}", self.code(), refusal.code()),
            _ => self.code().to_owned(),
        }
    }
}

impl AuthoritativeRow {
    /// docs/spec/sync/push.yaml, Answered
    #[must_use]
    pub fn plain(row: Option<&value::Object>, collaborative: &[&str]) -> String {
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        match row {
            None => hasher.value(&value::Value::Null),
            Some(row) => {
                let kept = |(name, value): &(&str, &value::Value)| {
                    Self::kept(name, matches!(value, value::Value::Bytes(_)), collaborative)
                };
                hasher.object(
                    row.iter().filter(kept).count(),
                    &mut row.iter().filter(kept),
                )
            }
        };
        value::Hex::encode(&hasher.finish())
    }

    /// docs/spec/fields/sealed.yaml, Unindexed
    pub(crate) fn kept(name: &str, veiled: bool, collaborative: &[&str]) -> bool {
        name != "_id" && name != "_creationTime" && (veiled || !collaborative.contains(&name))
    }

    #[must_use]
    pub fn plain_encoded(row: Option<value::Entries<'_>>, collaborative: &[&str]) -> String {
        let mut hasher = value::Hasher::new(value::Domain::PLAIN);
        match row {
            None => hasher.value(&value::Value::Null),
            Some(row) => {
                let kept = |(name, value): &(&str, &[u8])| {
                    Self::kept(
                        name,
                        value.first() == Some(&value::Tag::BYTES),
                        collaborative,
                    )
                };
                hasher.entries(row.clone().filter(kept).count(), &mut row.filter(kept))
            }
        };
        value::Hex::encode(&hasher.finish())
    }

    #[must_use]
    pub(crate) fn with_row(&self, row: Option<value::Shared>) -> Self {
        Self {
            table: self.table.clone(),
            local_document_id: self.local_document_id.clone(),
            server_document_id: self.server_document_id.clone(),
            plain_hash: self.plain_hash.clone(),
            row,
            pairs: self.pairs.clone(),
            logical_clock: self.logical_clock,
            received_time: self.received_time,
        }
    }
}
