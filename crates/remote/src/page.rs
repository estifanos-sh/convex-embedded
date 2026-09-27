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
pub const PAGE_BATCH: usize = 6;

/// Rows one page opens with at most, the Lexicon's `numItems` bound.
pub const PAGE_ROWS: u32 = 64;

/// Page ids one inbox result lists at most.
pub const INBOX_PAGES: usize = 64;

/// The dirty pages the deployment lists for one replica, at most [`INBOX_PAGES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inbox {
    pub page_ids: Vec<String>,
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

    pub fn decode(value: Value) -> RemoteResult<Self> {
        let JsonValue::Object(mut fields) = JsonValue::from(value) else {
            return Err(RemoteError::protocol(
                "embedded:pull inbox must be an object",
            ));
        };
        let ids = fields.remove("pageIds");
        if !fields.is_empty() {
            return Err(RemoteError::protocol(
                "embedded:pull inbox carries unknown fields",
            ));
        }
        let page_ids: Vec<String> = serde_json::from_value(ids.unwrap_or(JsonValue::Null))?;
        if page_ids.len() > INBOX_PAGES {
            return Err(RemoteError::protocol(
                "embedded:pull inbox lists too many pages",
            ));
        }
        Ok(Self { page_ids })
    }
}

/// One `embedded:page` request.
#[derive(Debug, Clone, PartialEq)]
pub enum PageRequest {
    Open {
        function: String,
        args: JsonValue,
        after: Option<String>,
    },
    Rerun {
        page_ids: Vec<String>,
    },
    Close {
        page_id: String,
    },
}

impl PageRequest {
    pub fn args(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
    ) -> RemoteResult<ConvexArgs> {
        let mut request = Map::new();
        let kind = match self {
            Self::Open {
                function,
                args,
                after,
            } => {
                request.insert(
                    "functionName".to_owned(),
                    JsonValue::from(function.as_str()),
                );
                request.insert("args".to_owned(), args.clone());
                if let Some(after) = after {
                    request.insert("after".to_owned(), JsonValue::from(after.as_str()));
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
            Self::Close { page_id } => {
                request.insert("pageId".to_owned(), JsonValue::from(page_id.as_str()));
                "close"
            }
        };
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
    pub fn decode(value: Value) -> RemoteResult<Vec<Self>> {
        let JsonValue::Object(mut fields) = JsonValue::from(value) else {
            return Err(RemoteError::protocol(
                "embedded:page result must be an object",
            ));
        };
        let Some(JsonValue::Array(pages)) = fields.remove("pages") else {
            return Err(RemoteError::protocol("embedded:page result has no pages"));
        };
        if !fields.is_empty() {
            return Err(RemoteError::protocol(
                "embedded:page result carries unknown fields",
            ));
        }
        pages.into_iter().map(Self::decode_one).collect()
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
        let removed: Vec<PullMember> =
            serde_json::from_value(fields.remove("removed").unwrap_or(JsonValue::Null))?;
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
        let page: PullPage = serde_json::from_value(JsonValue::Object(fields))?;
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
