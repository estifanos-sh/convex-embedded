//! The row-sync wire: the `embedded:pull` reads that open and re-run the pages a replica holds,
//! the standing `rows` reads that watch them, and the `embedded:page`
//! request that removes a replica a cleared store left (docs/spec/sync/pages.yaml, Stateless).

use std::collections::BTreeMap;

use crate::{
    codec::Object,
    fields::Fields,
    pull::{Capability, Disclosed, Listed, PullChange, PullMember, PullMerge, PullPage, PullPart},
    push::{count, RuntimeWireIdentity},
    sync::{Timestamp, Value},
    ConvexArgs, RemoteError, RemoteResult,
};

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

    /// docs/spec/fields/feeds.yaml, Carried: whether the open `value` names may disclose a field,
    /// a first page no earlier page predicts or one naming fields it builds, so its read names the
    /// writer a carried snapshot opens under.
    fn carries(value: &Value) -> bool {
        let Value::Object(open) = value else {
            return true;
        };
        let names = |key: &str| match open.get(key) {
            Some(Value::Object(seam)) => ["built", "returned", "outlined"].into_iter().any(
                |name| matches!(seam.get(name), Some(Value::Array(fields)) if !fields.is_empty()),
            ),
            _ => false,
        };
        names("predicted")
            || names("after")
            || !(open.contains_key("after") || open.contains_key("predicted"))
    }
}

/// One page request: a read through `embedded:pull`, or the `embedded:page` removal.
#[derive(Debug, Clone, PartialEq)]
pub enum PageRequest {
    /// Every page the replica opens at once, each as [`Open::value`] names it: the deployment
    /// reads them at one snapshot, in order, as many as its transaction holds room for.
    Open { opens: Vec<Value> },
    Rerun {
        /// docs/spec/sync/pages.yaml, Watch: the page's span as its read answered it.
        span: ::value::Object,
        /// docs/spec/sync/pages.yaml, Fingerprint: the rows the store holds of the page, whose
        /// bodies the answer leaves out.
        known: Vec<u8>,
    },
    /// A replica this store left, which the deployment retires and unpins.
    Remove { replica_id: String },
}

impl PageRequest {
    /// Whether the request is a read a watching replica asks `embedded:pull` for.
    #[must_use]
    pub const fn reads(&self) -> bool {
        matches!(self, Self::Open { .. } | Self::Rerun { .. })
    }

    /// The request's arguments: a read names the replica `replica_id` only where a snapshot it
    /// carries opens under its writer (docs/spec/sync/pages.yaml, Stateless).
    pub fn args(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
    ) -> RemoteResult<ConvexArgs> {
        let (request, kind, replica_id) = match self {
            Self::Open { opens } => (
                Object::default().value("opens", Value::Array(opens.clone())),
                "open",
                opens.iter().any(Open::carries).then_some(replica_id),
            ),
            Self::Rerun { span, known } => (
                Object::of(span.clone()).value("known", Value::Bytes(known.clone())),
                "rerun",
                None,
            ),
            Self::Remove { replica_id: left } => (Object::default(), "remove", Some(left.as_str())),
        };
        let request = match replica_id {
            Some(replica_id) => request.text("replicaId", replica_id),
            None => request,
        };
        Ok(request
            .text("kind", kind)
            .value("runtime", runtime.value())
            .request())
    }
}

/// What `embedded:pull` read for a watching replica's open or re-run: each page's rows as of one
/// snapshot, and each group's spans, which name each page in order.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRead {
    pages: Vec<Value>,
    groups: Vec<Value>,
    /// docs/spec/fields/feeds.yaml, Carried
    opened: BTreeMap<String, Value>,
}

impl PageRead {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "embedded:pull page read")?;
        let pages = fields.array("pages")?;
        let groups = fields.array("groups")?;
        let opened = match fields.optional("opened") {
            None => BTreeMap::new(),
            Some(Value::Bytes(packed)) => carried(&Self::manifests(&pages)?, &packed)?,
            Some(_) => return Err(fields.invalid("opened", "bytes")),
        };
        fields.only(&[])?;
        Ok(Self {
            pages,
            groups,
            opened,
        })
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

    /// How many answers each group names, in order: one for a refused group, its pages for any
    /// other. An open's groups are its opens, in the order it named them.
    pub fn groups(&self) -> RemoteResult<Vec<usize>> {
        self.groups
            .iter()
            .map(|group| match (group.get("pages"), group.get("refused")) {
                (_, Some(_)) => Ok(1),
                (Some(Value::Array(pages)), None) => Ok(pages.len()),
                _ => Err(RemoteError::protocol(
                    "embedded:pull read group names no pages",
                )),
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

    /// Each page this read answered, named as `mint` names it, in order; a group the read itself
    /// refused answers its refusal (docs/spec/sync/pages.yaml, Stateless, Withheld).
    pub fn stage(self, mint: &mut dyn FnMut() -> String) -> RemoteResult<Vec<PageAnswer>> {
        let mut answers = Vec::with_capacity(self.pages.len());
        let mut pages = self.pages.into_iter();
        for group in self.groups {
            let Value::Object(group) = group else {
                return Err(RemoteError::protocol(
                    "embedded:pull read group names no pages",
                ));
            };
            if group.contains_key("refused") {
                pages.next();
                let mut slot = group;
                slot.insert("pageId".to_owned(), Value::String(String::new()));
                answers.push(PageAnswer::withheld(Value::Object(slot))?);
                continue;
            }
            let Some(Value::Array(named)) = group.get("pages") else {
                return Err(RemoteError::protocol(
                    "embedded:pull read group names no pages",
                ));
            };
            for registered in named {
                let Some(Value::Object(mut answer)) = pages.next() else {
                    return Err(RemoteError::protocol(
                        "embedded:pull read groups do not name the pages read",
                    ));
                };
                answer.insert("pageId".to_owned(), Value::String(mint()));
                seam(&mut answer, registered);
                answers.push(PageAnswer::decode_one(Value::Object(answer))?);
            }
        }
        Ok(answers)
    }
}

/// docs/spec/sync/pages.yaml, Watch: what a read's group names of a page's span, which the device
/// keeps with the page and its `rows` read and re-run send.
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

/// A held page's span: its standing `rows` read, which answers its rows' fingerprints as they
/// read now and the rows of it the device does not hold (docs/spec/sync/pages.yaml, Watch).
pub struct Span;

/// What a `rows` read answered: the rows the device does not hold, that it holds just the rows and
/// part it named, that the span no longer fits one page and is to be re-run, or its refusal.
#[derive(Debug, Clone, PartialEq)]
pub enum Spanned {
    Rows(Box<PageAnswer>),
    Holds,
    Split,
    Refused(Box<PageAnswer>),
}

impl Span {
    /// docs/spec/sync/pages.yaml, Watch: the `rows` read of the span `seam` names, the rows
    /// `known` does not name and its part unless it is `result`.
    #[must_use]
    pub fn rows(
        runtime: &RuntimeWireIdentity,
        seam: &::value::Object,
        known: Vec<u8>,
        result: Option<&str>,
        owed: bool,
    ) -> ConvexArgs {
        let mut rows = Object::of(seam.clone())
            .text("kind", "rows")
            .value("runtime", runtime.value())
            .value("known", Value::Bytes(known));
        if let Some(result) = result {
            rows = rows.text("result", result);
        }
        if owed {
            rows = rows.value("owed", Value::Boolean(true));
        }
        rows.request()
    }

    /// A `rows` answer for `page_id`, its rows named by fingerprint: each one it carries or one
    /// of `held`, which is sorted by fingerprint.
    pub fn fetched(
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

    /// The split, holding or refusal `value` answers, or its fields when it answers none.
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
        if fields.optional_boolean("split")? == Some(true) {
            fields.only(&[])?;
            return Ok(Ok(Spanned::Split));
        }
        if fields.optional_boolean("holds")? == Some(true) {
            fields.only(&[])?;
            return Ok(Ok(Spanned::Holds));
        }
        Ok(Err(fields))
    }
}

/// What the deployment answered for one page of a read.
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
    /// docs/spec/sync/pages.yaml, Withheld: the read refused the open's group, which holds
    /// nothing; the read's other groups stand.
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
            | Self::Refused { page_id, .. }
            | Self::Withheld { page_id, .. } => page_id,
        }
    }

    /// A read's refusal of one open's group (`{ pageId, refused, code, refusal? }`).
    fn withheld(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "embedded:pull refused group")?;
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

    /// One page's answer: an open's or a re-run's every member. The device reads a page's rows
    /// from its members and its own cursor.
    fn decode_one(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "embedded:pull page answer")?;
        let page_id = fields.string("pageId")?;
        let flag =
            |fields: &Fields, name: &str| matches!(fields.peek(name), Some(Value::Boolean(true)));
        if flag(&fields, "pending") {
            let seam = fields.optional("seam");
            fields.only(&["pending"])?;
            return Ok(Self::Pending { page_id, seam });
        }
        if let Some(refused) = fields.optional("refused") {
            let Value::String(refused) = refused else {
                return Err(RemoteError::protocol("embedded:pull refusal must be text"));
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
