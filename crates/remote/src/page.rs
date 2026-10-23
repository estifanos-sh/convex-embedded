//! The row-sync wire: the replica's inbox of dirty pages, and the `embedded:page` requests that
//! open, re-run and close the pages it holds.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    codec::{Number, Object},
    fields::Fields,
    pull::{PullMember, PullMembers, PullPage, PullPart},
    push::RuntimeWireIdentity,
    sync::Value,
    ConvexArgs, RemoteError, RemoteResult,
};

/// Pages one re-run mutation takes; the deployment refuses more.
pub const PAGE_BATCH: usize = storage::WIRE_PAGE_BATCH;

/// Page ids one inbox result lists at most.
pub const INBOX_PAGES: usize = storage::WIRE_INBOX_PAGES;

/// The dirty pages the deployment lists for one replica, at most [`INBOX_PAGES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inbox {
    pub page_ids: Vec<String>,
}

/// What an inbox read or a page request answered: its pages, or the epoch the deployment holds
/// pages at when the replica is at another (`{ kind: "epoch" }`).
#[derive(Debug, Clone, PartialEq)]
pub enum Answered<T> {
    Pages(T),
    Rebase(i64),
}

impl<T> Answered<T> {
    /// The epoch an epoch answer names, when `fields` are one.
    fn rebase(fields: &Fields) -> RemoteResult<Option<Self>> {
        if !matches!(fields.peek("kind"), Some(Value::String(kind)) if kind == "epoch") {
            return Ok(None);
        }
        let epoch = match fields.peek("epoch") {
            Some(Value::Float64(epoch)) => Number::decode(*epoch),
            _ => None,
        };
        fields.only(&["kind", "epoch"])?;
        let epoch = epoch.ok_or_else(|| RemoteError::protocol("an epoch answer names no epoch"))?;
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
        Ok(Object::default()
            .text("kind", "inbox")
            .text("replicaId", replica_id)
            .number("epoch", epoch)
            .value("runtime", runtime.value())
            .request())
    }

    pub fn decode(value: Value) -> RemoteResult<Answered<Self>> {
        let mut fields = Fields::open(value, "embedded:pull inbox")?;
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let ids = fields.array("pageIds")?;
        fields.only(&[])?;
        let page_ids = ids
            .into_iter()
            .map(|id| match id {
                Value::String(id) => Ok(id),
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
        args: Value,
        after: Option<String>,
        /// The row a local cursor stands after, for a later page no held page continues.
        boundary: Option<Value>,
        /// Where the device pinned the page's end: past a row, or at the end of the range.
        end: Option<Value>,
    },
    Rerun {
        page_ids: Vec<String>,
        /// The base the store holds each page at, by `page_ids`: a page held at another base than
        /// the deployment's is answered every body.
        bases: Vec<Option<i64>>,
    },
    Close {
        page_id: String,
    },
    /// A watching replica's subscription to one page it holds, read through `embedded:pull`.
    Watch {
        page_id: String,
    },
    /// What a watching replica took up from one page's answer, which the deployment answers
    /// later reads of the page against.
    Ack {
        page_id: String,
        taken: Taken,
    },
    /// Holds what a watching replica's read answered, under the registration it named.
    Hold {
        registration: Value,
    },
    /// Every page of a replica this store left, which the deployment removes in slices.
    Remove {
        replica_id: String,
    },
}

/// What the store took up of one page's answer, against the members and the result part the
/// deployment answered it against, which stand at `base`: each row the answer carried, by table
/// and id, with its member hash, each row the answer no longer returns, and the digest
/// of the part it carried whole. It costs what the answer changed, never the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub base: i64,
    pub changed: BTreeMap<(String, String), String>,
    pub removed: BTreeSet<(String, String)>,
    pub result: Option<String>,
}

impl Taken {
    /// `later`, taken after this, applied over it.
    pub fn then(&mut self, later: Self) {
        if later.result.is_some() {
            self.result = later.result;
        }
        for key in later.removed {
            self.changed.remove(&key);
            self.removed.insert(key);
        }
        for (key, hash) in later.changed {
            self.removed.remove(&key);
            self.changed.insert(key, hash);
        }
    }

    fn rows<'a>(rows: impl Iterator<Item = (&'a (String, String), Option<&'a str>)>) -> Value {
        Value::Array(
            rows.map(|((table, row_id), hash)| {
                let row = Object::default().text("table", table).text("rowId", row_id);
                match hash {
                    Some(hash) => row.text("hash", hash),
                    None => row,
                }
                .finish()
            })
            .collect(),
        )
    }
}

impl PageRequest {
    /// Whether the request is a read a watching replica asks `embedded:pull` for.
    #[must_use]
    pub const fn reads(&self) -> bool {
        matches!(self, Self::Open { .. } | Self::Rerun { .. })
    }

    /// The request's arguments; a read asks the deployment to keep its pages current.
    pub fn args(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        epoch: i64,
    ) -> RemoteResult<ConvexArgs> {
        let mut request = Object::default();
        let mut replica_id = replica_id;
        let kind = match self {
            Self::Open {
                function,
                args,
                after,
                boundary,
                end,
            } => {
                request = request
                    .text("functionName", function)
                    .value("args", args.clone());
                if let Some(after) = after {
                    request = request.text("after", after);
                }
                if let Some(boundary) = boundary {
                    request = request.value("boundary", boundary.clone());
                }
                if let Some(Value::Object(end)) = end {
                    request =
                        request.value("end", end.get("boundary").cloned().unwrap_or(Value::Null));
                }
                "open"
            }
            Self::Rerun { page_ids, bases } => {
                if page_ids.len() > PAGE_BATCH {
                    return Err(RemoteError::protocol(
                        "embedded:page re-runs too many pages",
                    ));
                }
                request = request
                    .value(
                        "pageIds",
                        Value::Array(page_ids.iter().cloned().map(Value::String).collect()),
                    )
                    .value(
                        "bases",
                        Value::Array(
                            bases
                                .iter()
                                .map(|base| {
                                    base.map_or(Value::Null, |base| {
                                        Value::Float64(Number::encode(base))
                                    })
                                })
                                .collect(),
                        ),
                    );
                "rerun"
            }
            Self::Close { page_id } | Self::Watch { page_id } => {
                request = request.text("pageId", page_id);
                if matches!(self, Self::Close { .. }) {
                    "close"
                } else {
                    "watch"
                }
            }
            Self::Ack { page_id, taken } => {
                request = request
                    .text("pageId", page_id)
                    .number("base", taken.base)
                    .value(
                        "changed",
                        Taken::rows(
                            taken
                                .changed
                                .iter()
                                .map(|(key, hash)| (key, Some(hash.as_str()))),
                        ),
                    )
                    .value(
                        "removed",
                        Taken::rows(taken.removed.iter().map(|key| (key, None))),
                    );
                if let Some(result) = &taken.result {
                    request = request.text("result", result);
                }
                "ack"
            }
            Self::Hold { registration } => {
                request = request.value("registration", registration.clone());
                "hold"
            }
            Self::Remove { replica_id: left } => {
                replica_id = left.as_str();
                "remove"
            }
        };
        if self.reads() {
            request = request.value("watch", Value::Boolean(true));
        }
        Ok(request
            .text("kind", kind)
            .text("replicaId", replica_id)
            .number("epoch", epoch)
            .value("runtime", runtime.value())
            .request())
    }
}

/// What `embedded:pull` read for a watching replica's open or re-run: each page's rows as of one
/// snapshot, and the registration `embedded:page` then holds them by, which names each in order.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRead {
    pages: Vec<Value>,
    registration: Value,
}

impl PageRead {
    pub fn decode(value: Value) -> RemoteResult<Answered<Self>> {
        let mut fields = Fields::open(value, "embedded:pull page read")?;
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let pages = fields.array("pages")?;
        let registration = fields.required("registration")?;
        fields.only(&[])?;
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
            registration: self.registered()?,
        }
        .args(runtime, replica_id, epoch)
    }

    /// The registration with each page's members, which the read leaves out: rebuilt from the
    /// page's answer, each row its `members` names, with the `plainHash` of the body the answer
    /// carried for it, if any. The registration names a closed group's one answer and each other
    /// group's pages in the order the read answered them.
    fn registered(&self) -> RemoteResult<Value> {
        let mut registration = self.registration.clone();
        let Some(Value::Array(groups)) = registration_groups(&mut registration) else {
            return Err(RemoteError::protocol(
                "embedded:pull registration names no groups",
            ));
        };
        let mut answers = self.pages.iter();
        for group in groups {
            let Value::Object(group) = group else {
                return Err(RemoteError::protocol(
                    "embedded:pull registration group is not an object",
                ));
            };
            if group.contains_key("closed") {
                answers.next();
                continue;
            }
            let Some(Value::Array(pages)) = group.get_mut("pages") else {
                return Err(RemoteError::protocol(
                    "embedded:pull registration group names no pages",
                ));
            };
            for page in pages {
                let (Value::Object(page), Some(answer)) = (page, answers.next()) else {
                    return Err(RemoteError::protocol(
                        "embedded:pull registration does not name the pages read",
                    ));
                };
                page.insert("members", members(answer)?);
            }
        }
        Ok(registration)
    }

    /// Each page this read answered, named by the registration `held` answered.
    pub fn answers(self, held: Value) -> RemoteResult<Answered<Vec<PageAnswer>>> {
        let mut fields = Fields::open(held, "embedded:page registration")?;
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let slots = fields.array("held")?;
        if !fields.is_empty() || slots.len() != self.pages.len() {
            return Err(RemoteError::protocol(
                "embedded:page registration does not name the pages read",
            ));
        }
        slots
            .into_iter()
            .zip(self.pages)
            .map(|(slot, page)| match (page, slot) {
                (Value::Object(mut answer), Value::Object(slot))
                    if !slot.contains_key("closed") =>
                {
                    answer.insert(
                        "pageId".to_owned(),
                        slot.get("pageId").cloned().unwrap_or(Value::Null),
                    );
                    PageAnswer::decode_one(Value::Object(answer), false)
                }
                (_, slot) => PageAnswer::decode_one(slot, false),
            })
            .collect::<RemoteResult<_>>()
            .map(Answered::Pages)
    }
}

fn registration_groups(registration: &mut Value) -> Option<&mut Value> {
    match registration {
        Value::Object(fields) => fields.get_mut("groups"),
        _ => None,
    }
}

/// A registered page's members as its answer names them: each row of its `members`, with the
/// member hash of a row a `changes` entry carried (its `hash`, else its body's `plainHash`); none
/// for an answer holding no rows.
fn members(answer: &Value) -> RemoteResult<Value> {
    let Some(Value::Array(rows)) = answer.get("members") else {
        return Ok(Value::Array(Vec::new()));
    };
    let mut carried = BTreeMap::new();
    if let Some(Value::Array(changes)) = answer.get("changes") {
        for change in changes {
            if let (
                Some(Value::String(table)),
                Some(Value::String(row_id)),
                Some(hash @ Value::String(_)),
            ) = (
                change.get("table"),
                change.get("rowId"),
                change.get("hash").or_else(|| change.get("plainHash")),
            ) {
                carried.insert((table.as_str(), row_id.as_str()), hash);
            }
        }
    }
    rows.iter()
        .map(|row| {
            let (Some(table @ Value::String(name)), Some(id @ Value::String(row_id))) =
                (row.get("table"), row.get("rowId"))
            else {
                return Err(RemoteError::protocol(
                    "embedded:pull page member names no row",
                ));
            };
            let member = Object::default()
                .value("table", table.clone())
                .value("id", id.clone());
            Ok(match carried.get(&(name.as_str(), row_id.as_str())) {
                Some(&hash) => member.value("hash", hash.clone()),
                None => member,
            }
            .finish())
        })
        .collect::<RemoteResult<Vec<_>>>()
        .map(Value::Array)
}

/// A replica's watch of one page it holds: an `embedded:pull` subscription the deployment keeps
/// current.
pub struct Watch;

/// What a watch answered: the page as it reads now, that it no longer fits one page and is to be
/// re-run, or the epoch the deployment holds pages at.
#[derive(Debug, Clone, PartialEq)]
pub enum Watched {
    Page(Box<PageAnswer>),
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

    /// The watch's answer, read from the result the subscription held.
    pub fn decode(value: Value) -> RemoteResult<Watched> {
        let rebase = matches!(value.get("kind"), Some(Value::String(kind)) if kind == "epoch");
        if rebase || matches!(value.get("split"), Some(Value::Boolean(true))) {
            let fields = Fields::open(value, "embedded:pull watch")?;
            if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
                return Ok(Watched::Rebase(epoch));
            }
            fields.only(&["split", "pageId"])?;
            return Ok(Watched::Split);
        }
        PageAnswer::decode_one(value, true).map(|answer| Watched::Page(Box::new(answer)))
    }
}

/// What the deployment answered for one page of an `embedded:page` request.
#[derive(Debug, Clone, PartialEq)]
pub enum PageAnswer {
    /// Its rows: its members (every one, or what a watch changed of them), full documents only
    /// for the rows whose hash changed.
    Rows { page_id: String, page: PullPage },
    /// A split's remainder, held dirty with nothing registered yet; the inbox lists it.
    Pending { page_id: String },
    /// The replica no longer holds the page.
    Closed { page_id: String },
    /// The handler threw: the page holds no rows, and stays held so a later grant re-runs it.
    Refused {
        page_id: String,
        refused: String,
        /// The Embedded code the run was refused with, and its `refusal`, when it was typed.
        code: Option<String>,
        refusal: Option<String>,
        /// The `ConvexError` data an application's handler threw, read from its Convex JSON.
        data: Option<Value>,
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

    /// The base a watch's rows were answered against, when they were.
    #[must_use]
    pub const fn base(&self) -> Option<i64> {
        match self {
            Self::Rows {
                page:
                    PullPage {
                        base,
                        members: PullMembers::Changed { .. },
                        ..
                    },
                ..
            } => Some(*base),
            _ => None,
        }
    }

    /// Whether the answer leaves its part standing, carrying none.
    #[must_use]
    pub const fn stands(&self) -> bool {
        matches!(
            self,
            Self::Rows {
                page: PullPage {
                    result: Some(PullPart::Stands),
                    ..
                },
                ..
            }
        )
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
        let mut fields = Fields::open(value, "embedded:page result")?;
        if let Some(Answered::Rebase(epoch)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(epoch));
        }
        let pages = fields.array("pages")?;
        fields.only(&[])?;
        pages
            .into_iter()
            .map(|page| Self::decode_one(page, false))
            .collect::<RemoteResult<_>>()
            .map(Answered::Pages)
    }

    /// One page's answer: a `watch`'s names the rows it changed and `removed` against the members
    /// the device last acknowledged, an open's or a re-run's every member. Its `continueCursor`
    /// is the deployment's to keep: the device reads a page's rows from its members and its own
    /// cursor.
    fn decode_one(value: Value, watch: bool) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "embedded:page answer")?;
        let page_id = fields.string("pageId")?;
        let flag =
            |fields: &Fields, name: &str| matches!(fields.peek(name), Some(Value::Boolean(true)));
        if flag(&fields, "pending") {
            fields.only(&["pending"])?;
            return Ok(Self::Pending { page_id });
        }
        if flag(&fields, "closed") {
            fields.only(&["closed"])?;
            return Ok(Self::Closed { page_id });
        }
        let removed = fields.present("removed");
        if let Some(refused) = fields.optional("refused") {
            let Value::String(refused) = refused else {
                return Err(RemoteError::protocol("embedded:page refusal must be text"));
            };
            let code = fields.optional_string("code")?;
            let refusal = fields.optional_string("refusal")?;
            let data = fields
                .optional_string("data")?
                .map(|data| {
                    storage::json::value(&data)
                        .map_err(|error| RemoteError::protocol(&error.to_string()))
                })
                .transpose()?;
            fields.only(&[])?;
            return Ok(Self::Refused {
                page_id,
                refused,
                code,
                refusal,
                data,
            });
        }
        fields.present("continueCursor");
        let members = if watch {
            PullMembers::Changed {
                removed: removed.map_or_else(|| Ok(Vec::new()), PullMember::decode_all)?,
            }
        } else {
            PullMembers::Whole(PullMember::decode_all(fields.required("members")?)?)
        };
        let page = PullPage::fields(fields, members)?;
        Ok(Self::Rows { page_id, page })
    }
}
