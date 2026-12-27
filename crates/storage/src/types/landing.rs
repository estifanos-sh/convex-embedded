//! docs/spec/sync/pages.yaml, Transport

use std::borrow::Cow;

use value::QueryKey;

use super::page::{Failure, Request};
use super::{Packed, RemoteFileState, Unreturned};
use crate::json::Raw;
use crate::room::UnitLanded;

/// docs/spec/storage/ids.md, Spelled
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostedId<'a>(&'a str);

impl<'a> HostedId<'a> {
    #[must_use]
    pub fn decode(text: &'a str) -> Option<Self> {
        value::Hosted::decode(text).map(|_| Self(text))
    }

    #[must_use]
    pub const fn text(self) -> &'a str {
        self.0
    }
}

/// docs/spec/sync/pages.yaml, Transport, Withheld; docs/spec/queries/watches.yaml, Refused
#[derive(Debug)]
pub enum ReadAnswer<'a> {
    Result {
        text: Cow<'a, str>,
        withheld: Option<Unreturned>,
        rows: Vec<RowAt<'a>>,
        files: Vec<File<'a>>,
        texts: Vec<Text<'a>>,
        stand: Vec<Stand<'a>>,
    },
    Refused(Failure),
    Withheld(Failure),
}

/// docs/spec/sync/pages.yaml, Projected
#[derive(Debug)]
pub struct RowAt<'a> {
    pub path: Cow<'a, str>,
    pub table: &'a str,
    pub keys: Option<Vec<Cow<'a, str>>>,
    /// docs/spec/fields/merge.yaml, Versioned
    pub embedded: Option<&'a Raw>,
    /// docs/spec/sync/peers.yaml, Landed
    pub units: Option<Vec<(String, UnitLanded)>>,
    /// docs/spec/fields/lineage.yaml, Packed
    pub refs: Option<Packed>,
    /// docs/spec/fields/lineage.yaml, Inline
    pub lineage: Option<&'a str>,
}

/// docs/spec/files/hosted.yaml, Rows
#[derive(Debug)]
pub struct File<'a> {
    pub storage: HostedId<'a>,
    pub file: RemoteFileState,
}

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug)]
pub struct Text<'a> {
    pub table: &'a str,
    pub row: &'a str,
    pub name: Cow<'a, str>,
    pub read: &'a Raw,
}

/// docs/spec/sync/pages.yaml, Stand
#[derive(Debug)]
pub struct Stand<'a> {
    pub cursor: Cow<'a, str>,
    pub at: Cow<'a, str>,
}

/// docs/spec/sync/pages.yaml, Watch
#[derive(Debug)]
pub struct Reply<'a> {
    pub query: QueryKey,
    pub request: &'a Request,
    pub answer: ReadAnswer<'a>,
}
