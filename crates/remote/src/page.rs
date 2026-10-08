//! The row-sync wire: the replica's inbox of dirty pages, and the `embedded:page` requests that
//! open, re-run and close the pages it holds.

use serde::Serialize;
use serde_json::{Map, Value as JsonValue};

use crate::{
    codec,
    pull::{PullMember, PullPage},
    push::RuntimeWireIdentity,
    sync::Value,
    ConvexArgs, RemoteError, RemoteResult,
};

/// Pages one re-run mutation takes; the deployment refuses more.
pub const PAGE_BATCH: usize = storage::WIRE_PAGE_BATCH;

/// Rows per page on the deployment: an open or re-run past twice this splits into pieces.
pub const PAGE_ROWS: usize = storage::WIRE_PAGE_ROWS;

/// Page ids one inbox result lists at most.
pub const INBOX_PAGES: usize = storage::WIRE_INBOX_PAGES;

/// The dirty pages the deployment lists for one replica, at most [`INBOX_PAGES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inbox {
    pub page_ids: Vec<String>,
}

/// What an inbox read or a page request answered: its pages, or the epoch the deployment holds
/// pages at when the replica is at another (`EMBEDDED_REBASE`).
#[derive(Debug, Clone, PartialEq)]
pub enum Answered<T> {
    Pages(T),
    Rebase(i64),
}

impl<T> Answered<T> {
    fn rebase(fields: &Map<String, JsonValue>) -> RemoteResult<Option<Self>> {
        if fields.get("code").and_then(JsonValue::as_str) != Some("EMBEDDED_REBASE") {
            return Ok(None);
        }
        let epoch = fields
            .get("epoch")
            .and_then(JsonValue::as_f64)
            .and_then(codec::Number::decode)
            .filter(|_| fields.len() == 2)
            .ok_or_else(|| RemoteError::protocol("an embedded rebase names no epoch"))?;
        Ok(Some(Self::Rebase(epoch)))
    }
}

impl Inbox {
    /// The inbox subscription's arguments for `replica_id` at `epoch`.
    pub fn args(
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
    ) -> RemoteResult<ConvexArgs> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Request<'a> {
            kind: &'static str,
            replica_id: &'a str,
            epoch: f64,
            runtime: &'a RuntimeWireIdentity,
        }
        codec::args(&Envelope {
            request: Request {
                kind: "inbox",
                replica_id,
                epoch: codec::Number::encode(epoch),
                runtime,
            },
        })
    }

    pub fn decode(value: Value) -> RemoteResult<Answered<Self>> {
        let JsonValue::Object(mut fields) = JsonValue::from(value) else {
            return Err(RemoteError::protocol(
                "embedded:pull inbox must be an object",
            ));
        };
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let ids = fields.remove("pageIds");
        if !fields.is_empty() {
            return Err(RemoteError::protocol(
                "embedded:pull inbox carries unknown fields",
            ));
        }
        let Some(JsonValue::Array(ids)) = ids else {
            return Err(RemoteError::protocol("embedded:pull inbox lists no pages"));
        };
        let page_ids = ids
            .into_iter()
            .map(|id| match id {
                JsonValue::String(id) => Ok(id),
                _ => Err(RemoteError::protocol(
                    "embedded:pull inbox page id is not text",
                )),
            })
            .collect::<RemoteResult<Vec<_>>>()?;
        if page_ids.len() > INBOX_PAGES {
            return Err(RemoteError::protocol(
                "embedded:pull inbox lists too many pages",
            ));
        }
        Ok(Answered::Pages(Self { page_ids }))
    }
}

/// One `embedded:page` request.
#[derive(Debug, Clone, PartialEq)]
pub enum PageRequest {
    Open {
        function: String,
        args: JsonValue,
        after: Option<String>,
        /// The row a local cursor stands after, for a later page no held page continues.
        boundary: Option<JsonValue>,
        /// Where the device pinned the page's end: past a row, or at the end of the range.
        end: Option<JsonValue>,
    },
    Rerun {
        page_ids: Vec<String>,
    },
    Close {
        page_id: String,
    },
    /// A watching replica's subscription to one page it holds, read through `embedded:pull`.
    Watch {
        page_id: String,
    },
    /// Holds what a watching replica's read answered, under the registration it named.
    Hold {
        registration: JsonValue,
    },
    /// Every page of a replica this store left, which the deployment removes in slices.
    Remove {
        replica_id: String,
    },
}

impl PageRequest {
    /// Whether the request is a read a watching replica asks `embedded:pull` for.
    #[must_use]
    pub const fn reads(&self) -> bool {
        matches!(self, Self::Open { .. } | Self::Rerun { .. })
    }

    pub fn args(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
    ) -> RemoteResult<ConvexArgs> {
        self.request(runtime, replica_id, epoch, false)
    }

    /// The request's arguments, for pages the replica watches when `watch` holds.
    pub fn request(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
        watch: bool,
    ) -> RemoteResult<ConvexArgs> {
        let mut request = Map::new();
        let mut replica_id = replica_id;
        let kind = match self {
            Self::Open {
                function,
                args,
                after,
                boundary,
                end,
            } => {
                request.insert(
                    "functionName".to_owned(),
                    JsonValue::from(function.as_str()),
                );
                request.insert("args".to_owned(), args.clone());
                if let Some(after) = after {
                    request.insert("after".to_owned(), JsonValue::from(after.as_str()));
                }
                if let Some(boundary) = boundary {
                    request.insert("boundary".to_owned(), boundary.clone());
                }
                if let Some(end) = end {
                    request.insert("end".to_owned(), end["boundary"].clone());
                }
                "open"
            }
            Self::Rerun { page_ids } => {
                if page_ids.len() > PAGE_BATCH {
                    return Err(RemoteError::protocol(
                        "embedded:page re-runs too many pages",
                    ));
                }
                request.insert("pageIds".to_owned(), JsonValue::from(page_ids.as_slice()));
                "rerun"
            }
            Self::Close { page_id } | Self::Watch { page_id } => {
                request.insert("pageId".to_owned(), JsonValue::from(page_id.as_str()));
                if matches!(self, Self::Close { .. }) {
                    "close"
                } else {
                    "watch"
                }
            }
            Self::Hold { registration } => {
                request.insert("registration".to_owned(), registration.clone());
                "hold"
            }
            Self::Remove { replica_id: left } => {
                replica_id = left.as_str();
                "remove"
            }
        };
        if watch && matches!(self, Self::Open { .. } | Self::Rerun { .. }) {
            request.insert("watch".to_owned(), JsonValue::Bool(true));
        }
        request.insert("kind".to_owned(), JsonValue::from(kind));
        request.insert("replicaId".to_owned(), JsonValue::from(replica_id));
        request.insert(
            "epoch".to_owned(),
            JsonValue::from(codec::Number::encode(epoch)),
        );
        request.insert("runtime".to_owned(), serde_json::to_value(runtime)?);
        codec::args(&Envelope {
            request: JsonValue::Object(request),
        })
    }
}

/// What `embedded:pull` read for a watching replica's open or re-run: each page's rows as of one
/// snapshot, and the registration `embedded:page` then holds them by, which names each in order.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRead {
    pages: Vec<JsonValue>,
    registration: JsonValue,
}

impl PageRead {
    pub fn decode(value: Value) -> RemoteResult<Answered<Self>> {
        let JsonValue::Object(mut fields) = JsonValue::from(value) else {
            return Err(RemoteError::protocol(
                "embedded:pull page read must be an object",
            ));
        };
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let (Some(JsonValue::Array(pages)), Some(registration)) =
            (fields.remove("pages"), fields.remove("registration"))
        else {
            return Err(RemoteError::protocol(
                "embedded:pull page read needs pages and a registration",
            ));
        };
        if !fields.is_empty() {
            return Err(RemoteError::protocol(
                "embedded:pull page read carries unknown fields",
            ));
        }
        Ok(Answered::Pages(Self {
            pages,
            registration,
        }))
    }

    /// The `embedded:page` request that holds what this read answered.
    pub fn hold(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
    ) -> RemoteResult<ConvexArgs> {
        PageRequest::Hold {
            registration: self.registration.clone(),
        }
        .args(runtime, replica_id, epoch)
    }

    /// Each page this read answered, named by the registration `held` answered.
    pub fn answers(self, held: Value) -> RemoteResult<Answered<Vec<PageAnswer>>> {
        let JsonValue::Object(mut fields) = JsonValue::from(held) else {
            return Err(RemoteError::protocol(
                "embedded:page registration must be an object",
            ));
        };
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let Some(JsonValue::Array(mut slots)) = fields.remove("held") else {
            return Err(RemoteError::protocol(
                "embedded:page registration names no pages",
            ));
        };
        if !fields.is_empty() || slots.len() != self.pages.len() {
            return Err(RemoteError::protocol(
                "embedded:page registration does not name the pages read",
            ));
        }
        for (slot, page) in slots.iter_mut().zip(self.pages) {
            if let (JsonValue::Object(answer), None) = (page, slot.get("closed")) {
                let page_id = slot.get("pageId").cloned().unwrap_or(JsonValue::Null);
                *slot = JsonValue::Object(answer);
                slot["pageId"] = page_id;
            }
        }
        PageAnswer::pages(slots)
    }
}

/// A replica's watch of one page it holds: an `embedded:pull` subscription the deployment keeps
/// current.
pub struct Watch;

/// What a watch answered: the page as it reads now, that it no longer fits one page and is to be
/// re-run, or the epoch the deployment holds pages at.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one answer lives for one turn; boxing its page would cost code for no memory saved"
)]
pub enum Watched {
    Page(PageAnswer),
    Split,
    Rebase(i64),
}

impl Watch {
    /// The watch subscription's arguments for `page_id`.
    pub fn args(
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
        page_id: &str,
    ) -> RemoteResult<ConvexArgs> {
        PageRequest::Watch {
            page_id: page_id.to_owned(),
        }
        .args(runtime, replica_id, epoch)
    }

    pub fn decode(value: Value) -> RemoteResult<Watched> {
        let JsonValue::Object(mut fields) = JsonValue::from(value) else {
            return Err(RemoteError::protocol(
                "embedded:pull watch must be an object",
            ));
        };
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Watched::Rebase(epoch));
        }
        if fields.get("split") == Some(&JsonValue::Bool(true)) {
            fields.remove("split");
            fields.remove("pageId");
            return if fields.is_empty() {
                Ok(Watched::Split)
            } else {
                Err(RemoteError::protocol(
                    "embedded:pull watch split carries rows",
                ))
            };
        }
        match PageAnswer::pages(vec![JsonValue::Object(fields)])? {
            Answered::Pages(mut pages) if pages.len() == 1 => {
                Ok(Watched::Page(pages.swap_remove(0)))
            }
            _ => Err(RemoteError::protocol(
                "embedded:pull watch answered no page",
            )),
        }
    }
}

/// What the deployment answered for one page of an `embedded:page` request.
#[derive(Debug, Clone, PartialEq)]
pub enum PageAnswer {
    /// Its rows: every member named, full documents only for the rows whose hash changed.
    Rows {
        page_id: String,
        page: PullPage,
        removed: Vec<PullMember>,
        continue_cursor: Option<String>,
    },
    /// A split's remainder, held dirty with nothing registered yet; the inbox lists it.
    Pending { page_id: String },
    /// The replica no longer holds the page.
    Closed { page_id: String },
    /// The handler threw: the page holds no rows, and stays held so a later grant re-runs it.
    Refused {
        page_id: String,
        refused: String,
        removed: Vec<PullMember>,
    },
}

impl PageAnswer {
    /// The answer with its rows read at `snapshot`.
    #[must_use]
    pub fn at(mut self, snapshot: Option<f64>) -> Self {
        if let Self::Rows { page, .. } = &mut self {
            page.read_at = snapshot;
        }
        self
    }

    #[must_use]
    pub fn page_id(&self) -> &str {
        match self {
            Self::Rows { page_id, .. }
            | Self::Pending { page_id }
            | Self::Closed { page_id }
            | Self::Refused { page_id, .. } => page_id,
        }
    }

    /// Every page an `embedded:page` result answers, in order.
    pub fn decode(value: Value) -> RemoteResult<Answered<Vec<Self>>> {
        let JsonValue::Object(mut fields) = JsonValue::from(value) else {
            return Err(RemoteError::protocol(
                "embedded:page result must be an object",
            ));
        };
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let Some(JsonValue::Array(pages)) = fields.remove("pages") else {
            return Err(RemoteError::protocol("embedded:page result has no pages"));
        };
        if !fields.is_empty() {
            return Err(RemoteError::protocol(
                "embedded:page result carries unknown fields",
            ));
        }
        Self::pages(pages)
    }

    fn pages(pages: Vec<JsonValue>) -> RemoteResult<Answered<Vec<Self>>> {
        pages
            .into_iter()
            .map(Self::decode_one)
            .collect::<RemoteResult<_>>()
            .map(Answered::Pages)
    }

    fn decode_one(json: JsonValue) -> RemoteResult<Self> {
        let JsonValue::Object(mut fields) = json else {
            return Err(RemoteError::protocol(
                "embedded:page answer must be an object",
            ));
        };
        let Some(JsonValue::String(page_id)) = fields.remove("pageId") else {
            return Err(RemoteError::protocol("embedded:page answer has no page id"));
        };
        let flag = |fields: &Map<String, JsonValue>, name: &str| {
            fields
                .get(name)
                .is_some_and(|value| *value == JsonValue::Bool(true))
                && fields.len() == 1
        };
        if flag(&fields, "pending") {
            return Ok(Self::Pending { page_id });
        }
        if flag(&fields, "closed") {
            return Ok(Self::Closed { page_id });
        }
        let removed = PullMember::decode_all(fields.remove("removed").unwrap_or(JsonValue::Null))?;
        if let Some(refused) = fields.remove("refused") {
            let JsonValue::String(refused) = refused else {
                return Err(RemoteError::protocol("embedded:page refusal must be text"));
            };
            if !fields.is_empty() {
                return Err(RemoteError::protocol("embedded:page refusal carries rows"));
            }
            return Ok(Self::Refused {
                page_id,
                refused,
                removed,
            });
        }
        let continue_cursor = match fields.remove("continueCursor") {
            Some(JsonValue::String(cursor)) => Some(cursor),
            Some(JsonValue::Null) => None,
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:page answer needs a continue cursor",
                ))
            }
        };
        let page = PullPage::decode_json(JsonValue::Object(fields))?;
        Ok(Self::Rows {
            page_id,
            page,
            removed,
            continue_cursor,
        })
    }
}

#[derive(Serialize)]
struct Envelope<T> {
    request: T,
}
