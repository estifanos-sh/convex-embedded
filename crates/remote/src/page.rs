//! The row-sync wire: the `embedded:pull` reads that open and re-run the pages a replica holds and
//! the watches that keep them current, and the `embedded:page` requests that hold, acknowledge and
//! close them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What a staged page's id begins with until its hold names it: no id the deployment issues does.
const STAGED: &str = "~";

use crate::{
    codec::{Number, Object},
    fields::Fields,
    pull::{
        Capability, Disclosed, PullChange, PullMember, PullMembers, PullMerge, PullPage, PullPart,
    },
    push::{count, Pinned, RuntimeWireIdentity},
    sync::{SerializedArgs, SyncClient, Value},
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
    Open {
        opens: Vec<Value>,
        /// docs/spec/sync/pages.yaml, Detected
        token: Option<String>,
    },
    /// docs/spec/sync/pages.yaml, Detected
    Detect {
        open: Value,
        detection: String,
        push: bool,
    },
    Rerun {
        page_id: String,
        /// The base the store holds the page at: a page held at another base than the
        /// deployment's is answered every body.
        base: Option<i64>,
    },
    /// Closes `page_ids` in order; the deployment answers each it closed, as many as its
    /// transaction holds room for.
    Close { page_ids: Vec<String> },
    /// A watching replica's subscription to one page it holds, read through `embedded:pull`.
    Watch { page_id: String },
    /// What a watching replica took up from its pages' answers, which the deployment answers
    /// later reads of each page against. It applies them in order while its transaction holds
    /// back as much as the largest one spent, and answers how many it applied.
    Ack {
        /// Each page as [`Taken::page`] names it.
        pages: Vec<Value>,
    },
    /// docs/spec/sync/pages.yaml, Hold
    Hold {
        registration: Value,
        pins: Vec<Value>,
    },
    /// Every page of a replica this store left, which the deployment removes in slices.
    Remove { replica_id: String },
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

    /// The page `page_id` as an `ack` names it: what its answer changed, at the base it was made
    /// against.
    #[must_use]
    pub fn page(&self, page_id: &str) -> Value {
        let page = Object::default()
            .text("pageId", page_id)
            .number("base", self.base)
            .value(
                "changed",
                Self::rows(
                    self.changed
                        .iter()
                        .map(|(key, hash)| (key, Some(hash.as_str()))),
                ),
            )
            .value(
                "removed",
                Self::rows(self.removed.iter().map(|key| (key, None))),
            );
        match &self.result {
            Some(result) => page.text("result", result),
            None => page,
        }
        .finish()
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

    /// The request's arguments.
    pub fn args(
        &self,
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        era: i64,
    ) -> RemoteResult<ConvexArgs> {
        let mut request = Object::default();
        let mut replica_id = replica_id;
        let kind = match self {
            Self::Open { opens, token } => {
                request = request.value("opens", Value::Array(opens.clone()));
                if let Some(token) = token {
                    request = request.text("token", token);
                }
                "open"
            }
            Self::Detect {
                open,
                detection,
                push,
            } => {
                request = request
                    .value("open", open.clone())
                    .text("detection", detection);
                if *push {
                    request = request.value("push", Value::Boolean(true));
                }
                "detect"
            }
            Self::Rerun { page_id, base } => {
                request = request.text("pageId", page_id).value(
                    "base",
                    base.map_or(Value::Null, |base| Value::Float64(Number::encode(base))),
                );
                "rerun"
            }
            Self::Close { page_ids } => {
                request = request.value(
                    "pageIds",
                    Value::Array(page_ids.iter().cloned().map(Value::String).collect()),
                );
                "close"
            }
            Self::Watch { page_id } => {
                request = request.text("pageId", page_id);
                "watch"
            }
            Self::Ack { pages } => {
                request = request.value("pages", Value::Array(pages.clone()));
                "ack"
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
            Some(Value::Bytes(packed)) => Self::carried(&pages, &packed)?,
            Some(_) => return Err(fields.invalid("opened", "bytes")),
        };
        if !matches!(fields.optional("detections"), None | Some(Value::Array(_))) {
            return Err(fields.invalid("detections", "array"));
        }
        fields.only(&[])?;
        Ok(Answered::Pages(Self {
            pages,
            registration,
            opened,
        }))
    }

    /// docs/spec/fields/feeds.yaml, Carried: `count(n) count(place)* u64(size) block`.
    fn carried(pages: &[Value], packed: &[u8]) -> RemoteResult<BTreeMap<String, Value>> {
        let refused = |_| RemoteError::protocol("carried snapshots that do not read");
        let merges = Self::manifests(pages)?;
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
            let snapshot = Self::snapshot(&mut reader, capability).map_err(refused)?;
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
            registration: self.registered()?,
            pins,
        }
        .args(runtime, replica_id, era)
    }

    /// The one page a read of one open answered rows for, held as one page: what a lone open's
    /// pushed answer is taken as (docs/spec/sync/pages.yaml, Detected).
    #[must_use]
    pub(crate) fn alone(&self) -> Option<&Value> {
        let [page] = self.pages.as_slice() else {
            return None;
        };
        let Some(Value::Array(groups)) = self.registration.get("groups") else {
            return None;
        };
        let [group] = groups.as_slice() else {
            return None;
        };
        let one = matches!(group.get("pages"), Some(Value::Array(pages)) if pages.len() == 1);
        let rows = ["pending", "refused", "closed"]
            .iter()
            .all(|key| page.get(key).is_none());
        (one && rows).then_some(page)
    }

    /// The read as a re-run of `page_id` reads it: the page and its registration at `base`,
    /// the group replacing the page (docs/spec/sync/pages.yaml, Detected).
    pub(crate) fn rerun(&mut self, page_id: &str, base: i64) {
        let base = Value::Float64(Number::encode(base));
        if let Some(Value::Object(page)) = self.pages.first_mut() {
            page.insert("pageId".to_owned(), Value::String(page_id.to_owned()));
            page.insert("base".to_owned(), base.clone());
        }
        let Value::Object(registration) = &mut self.registration else {
            return;
        };
        let Some(Value::Array(groups)) = registration.get_mut("groups") else {
            return;
        };
        let Some(Value::Object(group)) = groups.first_mut() else {
            return;
        };
        if let Some(Value::Array(pages)) = group.get_mut("pages") {
            if let Some(Value::Object(page)) = pages.first_mut() {
                page.insert("base".to_owned(), base);
            }
        }
        group.insert("replaces".to_owned(), Value::String(page_id.to_owned()));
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
        let registration = self.registered()?;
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
                answers.push(PageAnswer::decode_one(Value::Object(answer), false)?);
            }
        }
        Ok((answers, registration))
    }

    /// The registration with each page's members, which the read leaves out: rebuilt from the
    /// page's answer, each member with the hash of the body the answer carried for it, if any. The registration names a closed or refused group's one answer and
    /// each other group's pages in the order the read answered them.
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
            if group.contains_key("closed") || group.contains_key("refused") {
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
                    PageAnswer::decode_one(Value::Object(answer), false)
                }
                (_, slot) => PageAnswer::decode_one(slot, false),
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

fn seam(answer: &mut ::value::Object, registered: &Value) {
    let Value::Object(page) = registered else {
        return;
    };
    if !answer.contains_key("base") {
        return;
    }
    let seam: ::value::Object = ["edge", "order", "built", "returned", "outlined"]
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), page.get(name)?.clone())))
        .collect();
    if !seam.is_empty() {
        answer.insert("seam".to_owned(), Value::Object(seam));
    }
}

fn registration_groups(registration: &mut Value) -> Option<&mut Value> {
    match registration {
        Value::Object(fields) => fields.get_mut("groups"),
        _ => None,
    }
}

/// A registered page's members as its answer names them: each row of its `members`, or of its
/// changes in order where it names none, with the member hash of a row a change carried
/// (docs/spec/sync/pages.yaml, Lean); none for an answer holding no rows.
fn members(answer: &Value) -> RemoteResult<Value> {
    let Some(Value::Array(changes)) = answer.get("changes") else {
        return Ok(Value::Array(Vec::new()));
    };
    let hashes = crate::pull::hashes(changes, answer.get("files"))?;
    let mut carried = BTreeMap::new();
    for (change, (plain, hash)) in changes.iter().zip(hashes) {
        let (table, row_id) = named_row(change)?;
        carried.insert((table.as_str(), row_id.as_str()), hash.unwrap_or(plain));
    }
    let listed = match answer.get("members") {
        Some(Value::Array(rows)) => rows,
        _ => changes,
    };
    listed
        .iter()
        .map(|listed| {
            let (table, row_id) = named_row(listed)?;
            let member = Object::default().text("table", table).text("id", row_id);
            Ok(match carried.get(&(table.as_str(), row_id.as_str())) {
                Some(hash) => member.text("hash", hash),
                None => member,
            }
            .finish())
        })
        .collect::<RemoteResult<Vec<_>>>()
        .map(Value::Array)
}

fn named_row(row: &Value) -> RemoteResult<(&String, &String)> {
    match (row.get("table"), row.get("rowId")) {
        (Some(Value::String(table)), Some(Value::String(row_id))) => Ok((table, row_id)),
        _ => Err(RemoteError::protocol(
            "embedded:pull page member names no row",
        )),
    }
}

/// A replica's watch of one page it holds: an `embedded:pull` subscription the deployment keeps
/// current.
pub struct Watch;

pub(crate) struct WatchFrame {
    replica_id: String,
    era: i64,
    head: Arc<str>,
    tail: Arc<str>,
}

impl WatchFrame {
    pub(crate) fn holds(&self, replica_id: &str, era: i64) -> bool {
        self.era == era && self.replica_id == replica_id
    }

    pub(crate) fn args(&self, page_id: &Arc<str>) -> SerializedArgs {
        let plain = page_id
            .bytes()
            .all(|byte| byte >= 0x20 && byte != b'"' && byte != b'\\');
        let middle = if plain {
            Arc::clone(page_id)
        } else {
            let mut json = String::new();
            storage::json::write(&Value::String(page_id.to_string()), &mut json);
            Arc::from(
                json.strip_prefix('"')
                    .and_then(|json| json.strip_suffix('"'))
                    .unwrap_or_default(),
            )
        };
        SerializedArgs::spliced(&self.head, &middle, &self.tail)
    }
}

/// What a watch answered: the page as it reads now, that it no longer fits one page and is to be
/// re-run, or the era the deployment holds pages at.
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
        era: i64,
        page_id: &str,
    ) -> RemoteResult<ConvexArgs> {
        PageRequest::Watch {
            page_id: page_id.to_owned(),
        }
        .args(runtime, replica_id, era)
    }

    pub(crate) fn frame(
        runtime: &RuntimeWireIdentity,
        replica_id: &str,
        era: i64,
    ) -> RemoteResult<WatchFrame> {
        const PAGE: &str = r#""pageId":""#;
        let json = SyncClient::json(Self::args(runtime, replica_id, era, "")?);
        let at = json
            .find(PAGE)
            .map(|at| at + PAGE.len())
            .ok_or_else(|| RemoteError::protocol("a watch's arguments name its page"))?;
        let (head, tail) = json.split_at(at);
        Ok(WatchFrame {
            replica_id: replica_id.to_owned(),
            era,
            head: head.into(),
            tail: tail.into(),
        })
    }

    /// Whether the watch's answer changes nothing of its page.
    pub(crate) fn stands(value: &Value) -> bool {
        matches!(value.get("changes"), Some(Value::Array(changes)) if changes.is_empty())
            && value.get("removed").is_none_or(
                |removed| matches!(removed, Value::Array(removed) if removed.is_empty()),
            )
            && value.get("result").is_none()
    }

    /// The watch's answer, read from the result the subscription held.
    pub fn decode(value: Value) -> RemoteResult<Watched> {
        let rebase = matches!(value.get("kind"), Some(Value::String(kind)) if kind == "era");
        if rebase || matches!(value.get("split"), Some(Value::Boolean(true))) {
            let fields = Fields::open(value, "embedded:pull watch")?;
            if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
                return Ok(Watched::Rebase(era));
            }
            fields.only(&["split", "pageId", "base"])?;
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
    /// A split's remainder, held dirty with nothing read yet; its watch answers it split.
    Pending { page_id: String },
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

    /// Whether the answer's rows changed what the deployment answered against: a body carried, a
    /// row dropped or a part carried.
    #[must_use]
    pub(crate) fn owed(&self) -> bool {
        matches!(self, Self::Rows { page, .. } if page.owed())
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

    /// How many of an `ack`'s pages the deployment applied, in order (`{ acknowledged }`).
    pub fn acknowledged(value: Value) -> RemoteResult<Answered<usize>> {
        let mut fields = Fields::open(value, "embedded:page ack result")?;
        if let Some(Answered::Rebase(era)) = Answered::<()>::rebase(&fields)? {
            return Ok(Answered::Rebase(era));
        }
        let acknowledged = fields.index("acknowledged")?;
        fields.only(&[])?;
        Ok(Answered::Pages(acknowledged))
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
            .map(|page| Self::decode_one(page, false))
            .collect::<RemoteResult<_>>()
            .map(Answered::Pages)
    }

    /// One page's answer: a `watch`'s names the rows it changed and `removed` against the members
    /// the device last acknowledged, an open's or a re-run's every member. The device reads a
    /// page's rows from its members and its own cursor.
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
        let members = if watch {
            Some(PullMembers::Changed {
                removed: removed.map_or_else(|| Ok(Vec::new()), PullMember::decode_all)?,
            })
        } else {
            fields
                .present("members")
                .map(PullMember::decode_all)
                .transpose()?
                .map(PullMembers::Whole)
        };
        let page = PullPage::fields(fields, members)?;
        Ok(Self::Rows { page_id, page })
    }
}
