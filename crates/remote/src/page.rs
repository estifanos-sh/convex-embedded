//! The row-sync wire: the `embedded:pull` reads that open and re-run the pages a replica holds,
//! the spans that watch them and the rows a span's change fetches, and the `embedded:page`
//! requests that hold and close them.

use std::collections::BTreeMap;

/// What a staged page's id begins with until its hold names it: no id the deployment issues does.
const STAGED: &str = "~";

use crate::{
    codec::{Number, Object},
    fields::Fields,
    pull::{Capability, Disclosed, Listed, PullChange, PullMember, PullMerge, PullPage, PullPart},
    push::{count, Pinned, RuntimeWireIdentity},
    sync::{Timestamp, Value},
    ConvexArgs, RemoteError, RemoteResult,
};

/// What a page read or a page request answered: its pages, or the era the deployment holds
/// pages at when the replica is at another (`{ kind: "era" }`).
#[derive(Debug, Clone, PartialEq)]
pub enum Answered<T> {
    Pages(T),
    Rebase(i64),
}

impl<T> Answered<T> {
    /// The era an era answer names, when `fields` are one.
    fn rebase(fields: &Fields) -> RemoteResult<Option<Self>> {
        if !matches!(fields.peek("kind"), Some(Value::String(kind)) if kind == "era") {
            return Ok(None);
        }
        let era = match fields.peek("era") {
            Some(Value::Float64(era)) => Number::decode(*era),
            _ => None,
        };
        fields.only(&["kind", "era"])?;
        let era = era.ok_or_else(|| RemoteError::protocol("an era answer names no era"))?;
        Ok(Some(Self::Rebase(era)))
    }
}

/// One page an `open` reads: a query's first page, or a later page of a held list.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub function: String,
    pub args: Value,
    /// docs/spec/sync/pages.yaml, Order
    pub after: Option<Value>,
    /// docs/spec/sync/pages.yaml, Predicted
    pub predicted: Option<Value>,
    /// The row a local cursor stands after, for a later page no held page continues.
    pub boundary: Option<Value>,
    /// Where the device pinned the page's end: past a row, or at the end of the range.
    pub end: Option<Value>,
}

impl Open {
    /// The open as its request names it.
    #[must_use]
    pub fn value(&self) -> Value {
        let mut open = Object::default()
            .text("functionName", &self.function)
            .value("args", self.args.clone());
        if let Some(after) = &self.after {
            open = open.value("after", after.clone());
        }
        if let Some(predicted) = &self.predicted {
            open = open.value("predicted", predicted.clone());
        }
        if let Some(boundary) = &self.boundary {
            open = open.value("boundary", boundary.clone());
        }
        if let Some(Value::Object(end)) = &self.end {
            open = open.value("end", end.get("boundary").cloned().unwrap_or(Value::Null));
        }
        open.finish()
    }
}

/// One `embedded:page` request.
#[derive(Debug, Clone, PartialEq)]
pub enum PageRequest {
    /// Every page the replica opens at once, each as [`Open::value`] names it: the deployment
    /// reads them at one snapshot, in order, as many as its transaction holds room for.
    Open { opens: Vec<Value> },
    Rerun {
        page_id: String,
        /// docs/spec/sync/pages.yaml, Watch: the page's span as its registration named it.
        span: ::value::Object,
        /// docs/spec/sync/pages.yaml, Fingerprint: the rows the store holds of the page, whose
        /// bodies the answer leaves out.
        known: Vec<u8>,
    },
    /// Closes `page_ids` in order; the deployment answers each it closed, as many as its
    /// transaction holds room for.
    Close { page_ids: Vec<String> },
    /// docs/spec/sync/pages.yaml, Hold
    Hold {
        registration: Value,
        pins: Vec<Value>,
    },
    /// Every page of a replica this store left, which the deployment removes in slices.
    Remove { replica_id: String },
}

impl PageRequest {
    /// Whether the request is a read a watching replica asks `embedded:pull` for.
    #[must_use]
    pub const fn reads(&self) -> bool {
        matches!(self, Self::Open { .. } | Self::Rerun { .. })
    }

    /// The request's arguments.
    pub fn args(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        era: i64,
    ) -> RemoteResult<ConvexArgs> {
        let mut request = match self {
            Self::Rerun { span, .. } => Object::of(span.clone()),
            _ => Object::default(),
        };
        let mut replica_id = replica_id;
        let kind = match self {
            Self::Open { opens } => {
                request = request.value("opens", Value::Array(opens.clone()));
                "open"
            }
            Self::Rerun { page_id, known, .. } => {
                request = request
                    .text("pageId", page_id)
                    .value("known", Value::Bytes(known.clone()));
                "rerun"
            }
            Self::Close { page_ids } => {
                request = request.value(
                    "pageIds",
                    Value::Array(page_ids.iter().cloned().map(Value::String).collect()),
                );
                "close"
            }
            Self::Hold { registration, pins } => {
                request = request
                    .value("registration", registration.clone())
                    .value("pins", Value::Array(pins.clone()));
                "hold"
            }
            Self::Remove { replica_id: left } => {
                replica_id = left.as_str();
                "remove"
            }
        };
        Ok(request
            .text("kind", kind)
            .text("replicaId", replica_id)
            .number("era", era)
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
    /// docs/spec/fields/feeds.yaml, Carried
    opened: BTreeMap<String, Value>,
}

impl PageRead {
    pub fn decode(value: Value) -> RemoteResult<Answered<Self>> {
        let mut fields = Fields::open(value, "embedded:pull page read")?;
        if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(era));
        }
        let pages = fields.array("pages")?;
        let registration = fields.required("registration")?;
        let opened = match fields.optional("opened") {
            None => BTreeMap::new(),
            Some(Value::Bytes(packed)) => carried(&Self::manifests(&pages)?, &packed)?,
            Some(_) => return Err(fields.invalid("opened", "bytes")),
        };
        fields.only(&[])?;
        Ok(Answered::Pages(Self {
            pages,
            registration,
            opened,
        }))
    }

    fn manifests(pages: &[Value]) -> RemoteResult<Vec<PullMerge>> {
        let mut merges = Vec::new();
        for page in pages {
            if let Some(Value::Array(changes)) = page.get("changes") {
                merges.extend(PullChange::merges(changes)?);
            }
        }
        Ok(merges)
    }

    /// How many answers each group of the registration names, in order: one for a closed or
    /// refused group, its pages for any other. An open's groups are its opens, in the order it named them.
    pub fn groups(&self) -> RemoteResult<Vec<usize>> {
        let Some(Value::Array(groups)) = self.registration.get("groups") else {
            return Err(RemoteError::protocol(
                "embedded:pull registration names no groups",
            ));
        };
        groups
            .iter()
            .map(|group| {
                match (
                    group.get("pages"),
                    group.get("closed").or_else(|| group.get("refused")),
                ) {
                    (_, Some(_)) => Ok(1),
                    (Some(Value::Array(pages)), None) => Ok(pages.len()),
                    _ => Err(RemoteError::protocol(
                        "embedded:pull registration group names no pages",
                    )),
                }
            })
            .collect()
    }

    pub(crate) fn opened(&mut self) -> BTreeMap<String, Value> {
        std::mem::take(&mut self.opened)
    }

    /// The merge manifests of every page this read answered.
    pub(crate) fn merges(&self) -> RemoteResult<Vec<PullMerge>> {
        Self::manifests(&self.pages)
    }

    /// The `embedded:page` request that holds what this read answered.
    pub fn hold(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        era: i64,
        pins: Vec<Value>,
    ) -> RemoteResult<ConvexArgs> {
        PageRequest::Hold {
            registration: self.registration.clone(),
            pins,
        }
        .args(runtime, replica_id, era)
    }

    /// Whether no group of pages the read registers closed since it was held: only then do its
    /// pages land before its hold answers.
    #[must_use]
    pub fn whole(&self) -> bool {
        matches!(self.registration.get("groups"), Some(Value::Array(groups)) if groups.iter().all(|group| group.get("closed").is_none()))
    }

    /// The page the read answered `index`th, as it is staged under `token` until its hold names
    /// its id (docs/spec/sync/pages.yaml, Staged).
    #[must_use]
    pub fn slot(token: &str, index: usize) -> String {
        format!("{}{index}", Self::slots(token))
    }

    /// What every page staged under `token` begins with.
    #[must_use]
    pub fn slots(token: &str) -> String {
        format!("{STAGED}{token}.")
    }

    /// Whether `page_id` names a staged page rather than one the deployment holds.
    #[must_use]
    pub fn staged(page_id: &str) -> bool {
        page_id.starts_with(STAGED)
    }

    /// The token a staged page is staged under, or `None` for a page the deployment holds.
    #[must_use]
    pub fn token(page_id: &str) -> Option<&str> {
        page_id
            .strip_prefix(STAGED)?
            .rsplit_once('.')
            .map(|(token, _)| token)
    }

    /// Each page this read answered, named by its slot under `token`, and the registration its
    /// hold sends; a group the read itself refused answers its refusal.
    pub fn stage(self, token: &str) -> RemoteResult<(Vec<PageAnswer>, Value)> {
        let registration = self.registration.clone();
        let Some(Value::Array(groups)) = self.registration.get("groups") else {
            return Err(RemoteError::protocol(
                "embedded:pull registration names no groups",
            ));
        };
        let mut answers = Vec::with_capacity(self.pages.len());
        let mut pages = self.pages.into_iter().enumerate();
        for group in groups {
            if let Value::Object(fields) = group {
                if fields.contains_key("refused") {
                    pages.next();
                    let mut slot = fields.clone();
                    slot.insert("pageId".to_owned(), Value::String(String::new()));
                    answers.push(PageAnswer::withheld(Value::Object(slot))?);
                    continue;
                }
            }
            let Some(Value::Array(named)) = group.get("pages") else {
                return Err(RemoteError::protocol(
                    "embedded:pull registration group names no pages",
                ));
            };
            for registered in named {
                let Some((index, Value::Object(mut answer))) = pages.next() else {
                    return Err(RemoteError::protocol(
                        "embedded:pull registration does not name the pages read",
                    ));
                };
                answer.insert("pageId".to_owned(), Value::String(Self::slot(token, index)));
                seam(&mut answer, registered);
                answers.push(PageAnswer::decode_one(Value::Object(answer))?);
            }
        }
        Ok((answers, registration))
    }

    fn registered_pages(registration: &Value) -> Vec<Option<&Value>> {
        let Some(Value::Array(groups)) = registration.get("groups") else {
            return Vec::new();
        };
        groups
            .iter()
            .flat_map(|group| match group.get("pages") {
                Some(Value::Array(pages)) => pages.iter().map(Some).collect::<Vec<_>>(),
                _ => vec![None],
            })
            .collect()
    }

    /// Each page this read answered, named by the registration `held` answered, and the first
    /// pins the hold took (docs/spec/fields/pins.yaml, Held).
    pub(crate) fn answers(
        self,
        held: Value,
    ) -> RemoteResult<Answered<(Vec<PageAnswer>, Vec<Pinned>)>> {
        let mut fields = Fields::open(held, "embedded:page registration")?;
        if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(era));
        }
        let slots = fields.array("held")?;
        let pinned = fields
            .array("pinned")?
            .into_iter()
            .map(Pinned::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        if !fields.is_empty() || slots.len() != self.pages.len() {
            return Err(RemoteError::protocol(
                "embedded:page registration does not name the pages read",
            ));
        }
        let registered = Self::registered_pages(&self.registration);
        slots
            .into_iter()
            .zip(self.pages)
            .zip(registered)
            .map(|((slot, page), registered)| match (page, slot) {
                (_, Value::Object(slot)) if slot.contains_key("refused") => {
                    PageAnswer::withheld(Value::Object(slot))
                }
                (Value::Object(mut answer), Value::Object(slot))
                    if !slot.contains_key("closed") =>
                {
                    answer.insert(
                        "pageId".to_owned(),
                        slot.get("pageId").cloned().unwrap_or(Value::Null),
                    );
                    if let Some(registered) = registered {
                        seam(&mut answer, registered);
                    }
                    PageAnswer::decode_one(Value::Object(answer))
                }
                (_, slot) => PageAnswer::decode_one(slot),
            })
            .collect::<RemoteResult<_>>()
            .map(|answers| Answered::Pages((answers, pinned)))
    }
}

/// What a staged read's hold answered for each page the read staged, in its order: the id it holds
/// the page under, that it holds none, or its group's refusal.
#[derive(Debug, Clone, PartialEq)]
pub enum Named {
    Held(String),
    Closed,
    Withheld {
        refused: String,
        code: String,
        refusal: Option<String>,
    },
}

impl Named {
    /// docs/spec/fields/pins.yaml, Held
    pub(crate) fn decode(value: Value) -> RemoteResult<Answered<(Vec<Self>, Vec<Pinned>)>> {
        let mut fields = Fields::open(value, "embedded:page registration")?;
        if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(era));
        }
        let slots = fields.array("held")?;
        let pinned = fields
            .array("pinned")?
            .into_iter()
            .map(Pinned::decode)
            .collect::<RemoteResult<Vec<_>>>()?;
        fields.only(&[])?;
        let named = slots
            .into_iter()
            .map(|slot| match &slot {
                Value::Object(fields) if fields.contains_key("refused") => {
                    match PageAnswer::withheld(slot)? {
                        PageAnswer::Withheld {
                            refused,
                            code,
                            refusal,
                            ..
                        } => Ok(Self::Withheld {
                            refused,
                            code,
                            refusal,
                        }),
                        _ => Err(RemoteError::protocol(
                            "embedded:page refused group names no refusal",
                        )),
                    }
                }
                Value::Object(fields) => {
                    let Some(Value::String(page_id)) = fields.get("pageId") else {
                        return Err(RemoteError::protocol(
                            "embedded:page registration names no page",
                        ));
                    };
                    Ok(if fields.contains_key("closed") {
                        Self::Closed
                    } else {
                        Self::Held(page_id.clone())
                    })
                }
                _ => Err(RemoteError::protocol(
                    "embedded:page registration names no page",
                )),
            })
            .collect::<RemoteResult<_>>()?;
        Ok(Answered::Pages((named, pinned)))
    }
}

/// docs/spec/sync/pages.yaml, Watch: what the registration names of a page's span, which the
/// device keeps with the page and its span, `rows` and re-run send.
fn seam(answer: &mut ::value::Object, registered: &Value) {
    let Value::Object(page) = registered else {
        return;
    };
    let seam: ::value::Object = page
        .iter()
        .filter(|(name, _)| *name != "dirty")
        .map(|(name, value)| (name.to_owned(), value.clone()))
        .collect();
    answer.insert("seam".to_owned(), Value::Object(seam));
}

/// A held page's span: the shared `embedded:pull` subscription that answers its rows'
/// fingerprints as they read now, and the `rows` read of what of it the device does not hold
/// (docs/spec/sync/pages.yaml, Watch).
pub struct Span;

/// What a span or a `rows` read answered: the span's fingerprints and its part's digest, the
/// rows the device does not hold, that the span no longer fits one page and is to be re-run, its
/// refusal, or the era the deployment holds pages at.
#[derive(Debug, Clone, PartialEq)]
pub enum Spanned {
    Prints { prints: Vec<u8>, result: String },
    Rows(Box<PageAnswer>),
    Split,
    Refused(Box<PageAnswer>),
    Rebase(i64),
}

impl Span {
    /// docs/spec/sync/pages.yaml, Watch: the span's arguments, what `seam` names of it, the
    /// runtime and the era.
    #[must_use]
    pub fn args(
        runtime: &RuntimeWireIdentity,
        era: i64,
        seam: &::value::Object,
        owed: bool,
    ) -> ConvexArgs {
        let span = Object::of(seam.clone())
            .text("kind", "span")
            .number("era", era)
            .value("runtime", runtime.value());
        if owed {
            span.value("owed", Value::Boolean(true))
        } else {
            span
        }
        .request()
    }

    /// The `rows` read of the span: the rows `known` does not name and its part unless it is
    /// `result`.
    #[must_use]
    pub fn rows(
        runtime: &RuntimeWireIdentity,
        era: i64,
        seam: &::value::Object,
        known: Vec<u8>,
        result: Option<&str>,
    ) -> ConvexArgs {
        let rows = Object::of(seam.clone())
            .text("kind", "rows")
            .number("era", era)
            .value("runtime", runtime.value())
            .value("known", Value::Bytes(known));
        match result {
            Some(result) => rows.text("result", result),
            None => rows,
        }
        .request()
    }

    /// A span's answer for `page_id`, its fingerprints sorted
    /// (docs/spec/sync/pages.yaml, Unchanged).
    pub fn decode(value: Value, page_id: &str) -> RemoteResult<Spanned> {
        let mut fields = match Self::other(value, page_id, "embedded:pull span")? {
            Ok(spanned) => return Ok(spanned),
            Err(fields) => fields,
        };
        let mut prints = Self::prints(&mut fields)?;
        prints.as_chunks_mut::<8>().0.sort_unstable();
        let result = fields.string("resultHash")?;
        fields.only(&[])?;
        Ok(Spanned::Prints { prints, result })
    }

    /// A `rows` answer for `page_id`, its rows named by fingerprint: each one it carries or one
    /// of `held`, which is sorted by fingerprint.
    pub(crate) fn fetched(
        value: Value,
        page_id: &str,
        held: &std::sync::Arc<[storage::RemotePrint]>,
    ) -> RemoteResult<Spanned> {
        let mut fields = match Self::other(value, page_id, "embedded:pull rows")? {
            Ok(spanned) => return Ok(spanned),
            Err(fields) => fields,
        };
        let prints = Self::prints(&mut fields)?;
        let packed = match fields.optional("opened") {
            None => None,
            Some(Value::Bytes(packed)) => Some(packed),
            Some(_) => return Err(fields.invalid("opened", "bytes")),
        };
        let mut page = PullPage::fields(fields, Listed::Prints(prints, held))?;
        if let Some(packed) = packed {
            page.opened = carried(&page.merge, &packed)?;
        }
        Ok(Spanned::Rows(Box::new(PageAnswer::Rows {
            page_id: page_id.to_owned(),
            page,
        })))
    }

    fn prints(fields: &mut Fields) -> RemoteResult<Vec<u8>> {
        let prints = fields.bytes("fingerprints")?;
        if prints.len() % 8 != 0 {
            return Err(fields.invalid("fingerprints", "8 bytes a row"));
        }
        Ok(prints)
    }

    /// The era, split or refusal `value` answers, or its fields when it answers none.
    fn other(
        value: Value,
        page_id: &str,
        what: &'static str,
    ) -> RemoteResult<Result<Spanned, Fields>> {
        let value = match value {
            Value::Object(mut refused) if refused.contains_key("refused") => {
                refused.insert("pageId".to_owned(), Value::String(page_id.to_owned()));
                return PageAnswer::decode_one(Value::Object(refused))
                    .map(|answer| Ok(Spanned::Refused(Box::new(answer))));
            }
            value => value,
        };
        let mut fields = Fields::open(value, what)?;
        if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
            return Ok(Ok(Spanned::Rebase(era)));
        }
        if fields.optional_boolean("split")? == Some(true) {
            fields.only(&[])?;
            return Ok(Ok(Spanned::Split));
        }
        Ok(Err(fields))
    }
}

/// What the deployment answered for one page of an `embedded:page` request.
#[derive(Debug, Clone, PartialEq)]
pub enum PageAnswer {
    /// Its rows: every one it holds, full documents only for the rows the device does not hold
    /// (docs/spec/sync/pages.yaml, Fingerprint).
    Rows { page_id: String, page: PullPage },
    /// A split's remainder, held dirty with nothing read yet, which the device re-runs over its
    /// span.
    Pending {
        page_id: String,
        seam: Option<Value>,
    },
    /// The replica no longer holds the page.
    Closed { page_id: String },
    /// The read refused the page's registration group, which the hold answers: the group
    /// holds nothing, and the other groups of the hold stand.
    Withheld {
        page_id: String,
        refused: String,
        code: String,
        refusal: Option<String>,
    },
    /// The handler threw: the page holds no rows, and stays held so a later grant re-runs it.
    Refused {
        page_id: String,
        refused: String,
        /// The Embedded code the run was refused with, and its `refusal`, when it was typed.
        code: Option<String>,
        refusal: Option<String>,
        /// The `ConvexError` data an application's handler threw, read from its Convex JSON.
        data: Option<Value>,
        seam: Option<Value>,
    },
}

impl PageAnswer {
    /// The answer with its rows read at `snapshot`.
    #[must_use]
    pub fn at(mut self, snapshot: Option<Timestamp>) -> Self {
        if let Self::Rows { page, .. } = &mut self {
            page.read_at = snapshot;
        }
        self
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
            | Self::Pending { page_id, .. }
            | Self::Closed { page_id }
            | Self::Refused { page_id, .. }
            | Self::Withheld { page_id, .. } => page_id,
        }
    }

    /// A hold's refusal of one page's group (`{ pageId, refused, code, refusal? }`).
    fn withheld(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "embedded:page refused group")?;
        let page_id = fields.string("pageId")?;
        let refused = fields.string("refused")?;
        let code = fields.string("code")?;
        let refusal = fields.optional_string("refusal")?;
        fields.only(&[])?;
        Ok(Self::Withheld {
            page_id,
            refused,
            code,
            refusal,
        })
    }

    /// Every page an `embedded:page` result answers, in order.
    pub fn decode(value: Value) -> RemoteResult<Answered<Vec<Self>>> {
        let mut fields = Fields::open(value, "embedded:page result")?;
        if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(era));
        }
        let pages = fields.array("pages")?;
        fields.only(&[])?;
        pages
            .into_iter()
            .map(Self::decode_one)
            .collect::<RemoteResult<_>>()
            .map(Answered::Pages)
    }

    /// One page's answer: an open's or a re-run's every member. The device reads a page's rows
    /// from its members and its own cursor.
    fn decode_one(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "embedded:page answer")?;
        let page_id = fields.string("pageId")?;
        let flag =
            |fields: &Fields, name: &str| matches!(fields.peek(name), Some(Value::Boolean(true)));
        if flag(&fields, "pending") {
            let seam = fields.optional("seam");
            fields.only(&["pending"])?;
            return Ok(Self::Pending { page_id, seam });
        }
        if flag(&fields, "closed") {
            fields.only(&["closed"])?;
            return Ok(Self::Closed { page_id });
        }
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
            let seam = fields.optional("seam");
            fields.only(&[])?;
            return Ok(Self::Refused {
                page_id,
                refused,
                code,
                refusal,
                data,
                seam,
            });
        }
        let members = fields
            .present("members")
            .map(PullMember::decode_all)
            .transpose()?;
        let page = PullPage::fields(fields, Listed::Members(members))?;
        Ok(Self::Rows { page_id, page })
    }
}

/// docs/spec/fields/feeds.yaml, Carried: `count(n) count(place)* u64(size) block`.
fn carried(merges: &[PullMerge], packed: &[u8]) -> RemoteResult<BTreeMap<String, Value>> {
    let refused = |_| RemoteError::protocol("carried snapshots that do not read");
    let mut reader = value::Reader::new(packed);
    let places = reader.list(&mut value::Reader::count).map_err(refused)?;
    let size = usize::try_from(reader.u64().map_err(refused)?)
        .ok()
        .filter(|size| *size <= value::Limits::FUNCTION_RESULT_BYTES)
        .ok_or_else(|| RemoteError::protocol("carried snapshots past a function's result"))?;
    let raw = lz4_flex::block::decompress(reader.rest(), size)
        .map_err(|_| RemoteError::protocol("carried snapshots that do not unpack"))?;
    let mut reader = value::Reader::new(&raw);
    let mut opened = BTreeMap::new();
    for place in places {
        let Some(PullMerge {
            reference,
            disclosed: Disclosed::Sealed(capability),
            ..
        }) = merges.get(place)
        else {
            return Err(RemoteError::protocol(
                "a carried snapshot names no sealed manifest",
            ));
        };
        let snapshot = snapshot(&mut reader, capability).map_err(refused)?;
        opened.insert(reference.clone(), snapshot);
    }
    reader.finish().map_err(refused)?;
    Ok(opened)
}

fn snapshot(
    reader: &mut value::Reader<'_>,
    capability: &Capability,
) -> Result<Value, value::Refusal> {
    let seq = count(capability.seq);
    let mut snapshot = Object::default().value("seq", seq.clone());
    if let Some(mark) = reader.option(&mut value::Reader::bytes)? {
        snapshot = snapshot.value("mark", Value::Bytes(mark));
    }
    let root = Value::Bytes(reader.bytes()?);
    let tops = Value::Bytes(reader.bytes()?);
    let pages = reader.list(&mut |reader| reader.bytes().map(Value::Bytes))?;
    let named = reader.list(&mut |reader| {
        Ok(Object::default()
            .text("table", reader.text()?)
            .text("id", reader.text()?)
            .text("lineage", reader.text()?)
            .finish())
    })?;
    Ok(snapshot
        .value("root", root)
        .value("tops", tops)
        .value("held", Value::Array(Vec::new()))
        .value(
            "capability",
            Object::default()
                .value("seq", seq)
                .text("cap", &capability.cap)
                .finish(),
        )
        .value(
            "page",
            Object::default()
                .value("pages", Value::Array(pages))
                .value("next", Value::Bytes(Vec::new()))
                .value("done", Value::Boolean(true))
                .finish(),
        )
        .value("named", Value::Array(named))
        .finish())
}
