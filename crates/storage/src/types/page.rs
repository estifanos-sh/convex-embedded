//! docs/spec/sync/pages.yaml, Held

use std::sync::Arc;

use value::{DocId, QueryKey, Version};

use super::{Changed, Released, Unreturned};

/// docs/spec/sync/pages.yaml, Held
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub request: Request,
    /// docs/spec/queries/pagination.yaml, Complete
    pub landed: Version,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// docs/spec/sync/pages.yaml, Projected
    Result {
        shape: value::Value,
        docs: Box<[Member]>,
        withheld: Option<Unreturned>,
    },
    /// docs/spec/queries/watches.yaml, Refused
    Failed(Failure),
}

/// docs/spec/sync/pages.yaml, Projected
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub doc: DocId,
    pub keys: Option<Box<[Box<str>]>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub path: Box<str>,
    pub args: value::Value,
    pub paged: Option<Paged>,
}

/// docs/spec/queries/pagination.yaml, Split
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paged {
    pub entry: QueryKey,
    pub position: u32,
    pub journal: Option<Box<str>>,
}

/// docs/spec/queries/watches.yaml, Refused; docs/spec/sync/pages.yaml, Withheld
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub message: Box<str>,
    pub code: Option<Box<str>>,
    pub refusal: Option<Box<str>>,
    pub data: Option<value::Value>,
}

/// docs/spec/queries/watches.yaml, Landed
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub query: QueryKey,
    pub page: Page,
    pub rows: Vec<Arc<value::Object>>,
    /// docs/spec/files/hosted.yaml, Rows; docs/spec/files/reads.yaml, Local
    pub files: Box<[Served]>,
    /// docs/spec/queries/watches.yaml, Holds; docs/spec/sync/peers.yaml, Released
    pub stands: bool,
}

/// docs/spec/files/hosted.yaml, Rows; docs/spec/files/reads.yaml, Local
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub local: Box<str>,
    pub url: Box<str>,
}

/// docs/spec/queries/watches.yaml, Transition
#[derive(Debug, Clone, Default)]
pub struct Landed {
    pub answers: Vec<Arc<Answer>>,
    pub released: Released,
    pub changed: Changed,
    /// docs/spec/sync/peers.yaml, Landed
    pub units: crate::room::LandedUnits,
    /// docs/spec/sync/pages.yaml, Abreast
    pub carried: Vec<Carried>,
    /// docs/spec/sync/remote.yaml, Transited
    pub named: Vec<String>,
    /// docs/spec/queries/watches.yaml, Late
    pub late: Box<[QueryKey]>,
    /// docs/spec/sync/peers.yaml, Switched
    pub switched: Vec<crate::RowKey>,
}

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    pub query: QueryKey,
    pub rows: Vec<CarriedRow>,
}

/// docs/spec/sync/pages.yaml, Abreast; docs/spec/sync/remote.yaml, Transited
#[derive(Debug, Clone, PartialEq)]
pub struct CarriedRow {
    pub table: Box<str>,
    pub hosted: Box<str>,
    pub row: Arc<value::Object>,
    /// docs/spec/fields/merge.yaml, Versioned
    pub embedded: Option<value::Value>,
}

/// docs/spec/mutations/online.yaml, Woken; docs/spec/queries/watches.yaml, Upgraded
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dormant {
    /// docs/spec/mutations/online.yaml, Woken
    pub listed: Vec<DocId>,
    /// docs/spec/mutations/online.yaml, Roused
    pub pages: std::collections::BTreeMap<QueryKey, Request>,
    /// docs/spec/queries/watches.yaml, Upgraded
    pub unlisted: Vec<DocId>,
}

impl Dormant {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.listed.is_empty() && self.unlisted.is_empty()
    }
}

impl Body {
    #[must_use]
    pub fn docs(&self) -> &[Member] {
        match self {
            Self::Result { docs, .. } => docs,
            Self::Failed(_) => &[],
        }
    }
}
