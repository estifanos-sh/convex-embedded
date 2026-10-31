//! The deployment the floor's core speaks to over its one socket, played in process as the sync
//! endpoint answers: the notes demo's documents as the deployment holds them, each page an open
//! asks for read from them, every hold, close, watch and ack granted, and every pushed record
//! applied.
//!
//! What it leaves out, so no row of the floor counts it:
//! - a collaborative field a page discloses is disclosed at seq 0 with no capability, so the
//!   device follows no feed and reads the field as the deployment's empty value, while a result
//!   carries a title as text the way a run returns it;
//! - a pushed record is answered `none`, as a run writing no collaborative field, so a field the
//!   device wrote settles back to the deployment's empty value and the device follows no feed for
//!   it;
//! - a search's page is the deployment's, the documents whose title holds the word, and the
//!   device's own search index is never read.

use binding::{CoreEffect, CoreInput};
use serde_json::Value as Json;

/// The deployment's table numbers, which its ids carry.
const DOCUMENTS: u32 = 10_001;
const META: u32 = 10_002;
const BLOCKS: u32 = 10_003;

const PROPS: &str = r#"{"backgroundColor":"default","textAlignment":"left","textColor":"default"}"#;

/// The prefix of the arguments that seed a store: `documents:read` with `prefix: "seed-<k>"`
/// discloses the `k`th run of `SEED` documents.
pub(super) const SEED: usize = 64;

/// The words titles are drawn from, so a search matches one document in eight.
pub(super) const WORDS: [&str; 8] = [
    "planning",
    "groceries",
    "travel",
    "meeting",
    "reading",
    "garden",
    "budget",
    "recipes",
];

/// A deployment's id for the `at`th row of table `number` (convex-backend
/// `crates/value/src/id_v6.rs`): base32 of the table number's varint, sixteen bytes and their
/// Fletcher-16 checksum.
fn hosted(number: u32, at: u64) -> String {
    let mut bytes = Vec::with_capacity(21);
    let mut table = number;
    loop {
        let low = u8::try_from(table & 0x7f).unwrap_or(0);
        table >>= 7;
        if table == 0 {
            bytes.push(low);
            break;
        }
        bytes.push(low | 0x80);
    }
    bytes.extend_from_slice(&u128::from(at).to_be_bytes());
    let (mut low, mut high) = (0u8, 0u8);
    for byte in &bytes {
        low = low.wrapping_add(*byte);
        high = high.wrapping_add(low);
    }
    bytes.extend_from_slice(&[low, high]);
    let digit = |value: u32| {
        let at = usize::try_from(value & 31).unwrap_or(0);
        char::from(
            b"0123456789abcdefghjkmnpqrstvwxyz"
                .get(at)
                .copied()
                .unwrap_or(b'0'),
        )
    };
    let mut out = String::new();
    let (mut held, mut bits) = (0u32, 0u32);
    for byte in bytes {
        held = (held << 8 | u32::from(byte)) & 0xFFFF;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(digit(held >> bits));
        }
    }
    if bits > 0 {
        out.push(digit(held << (5 - bits)));
    }
    out
}

/// One document as the deployment holds it.
#[derive(Clone)]
pub(super) struct Doc {
    pub(super) id: String,
    meta: String,
    block: String,
    created: u64,
    slug: String,
    title: String,
    updated: u64,
}

/// A page the device holds and watches: its members, and the query its watch answers on.
#[derive(Clone)]
struct Held {
    id: String,
    members: Vec<String>,
    query: Option<u64>,
    base: i64,
}

#[derive(Default, Clone)]
pub(super) struct Played {
    socket: u32,
    version: u64,
    query_set: u64,
    /// Newest first, by `updated`.
    pub(super) docs: Vec<Doc>,
    /// Every page held, across sessions as a deployment keeps them, each session's watch of it
    /// named by `query`.
    held: Vec<Held>,
    pages: usize,
    /// The records the session's pushes carried, which each answer's `readyThrough` counts.
    records: i64,
    inserted: u64,
    /// The blocks of the newest document, the one the session types into, in their index order.
    blocks: Vec<Block>,
}

#[derive(Clone)]
struct Block {
    id: String,
    created: u64,
}

impl Played {
    /// A deployment holding `n` documents, the newest with `blocks` blocks.
    pub(super) fn holding(n: u64, blocks: u64) -> Self {
        let mut docs: Vec<Doc> = (0..n)
            .map(|at| Doc {
                id: hosted(DOCUMENTS, at),
                meta: hosted(META, at),
                block: hosted(BLOCKS, at),
                created: at,
                slug: format!("note-{at}"),
                title: format!(
                    "Note {at} about {}",
                    WORDS[usize::try_from(at).unwrap_or(0) % WORDS.len()]
                ),
                updated: at,
            })
            .collect();
        docs.reverse();
        let blocks = docs.first().map_or_else(Vec::new, |doc| {
            (0..blocks.max(1))
                .map(|at| Block {
                    id: if at == 0 {
                        doc.block.clone()
                    } else {
                        hosted(BLOCKS, n + at)
                    },
                    created: doc.created + at,
                })
                .collect()
        });
        Self {
            docs,
            inserted: n,
            blocks,
            ..Self::default()
        }
    }

    /// A deployment as `self` is, its session ended: the device's next connection starts one.
    pub(super) fn reconnected(&mut self) {
        self.version = 0;
        self.query_set = 0;
        self.records = 0;
        for held in &mut self.held {
            held.query = None;
        }
    }

    /// What the deployment answers the sockets and frames `wire` carries.
    pub(super) fn replies(
        &mut self,
        wire: Vec<CoreEffect>,
    ) -> Result<Vec<CoreInput<'static>>, String> {
        let mut replies = Vec::new();
        for effect in wire {
            match effect {
                CoreEffect::Connect { socket, .. } => {
                    self.socket = socket;
                    self.reconnected();
                    replies.push(CoreInput::Connected {
                        socket,
                        failure: None,
                    });
                }
                CoreEffect::Send { message, .. } => {
                    if let Some(text) = self.reply(&message)? {
                        replies.push(CoreInput::Frame {
                            socket: self.socket,
                            text: text.into(),
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(replies)
    }

    /// The frame a transition of the query set carries `modifications` in.
    fn transition(&mut self, new: u64, modifications: &[String]) -> String {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            self.query_set,
            super::super::driver::timestamp(self.version),
            super::super::driver::timestamp(self.version + 1),
            modifications.join(",")
        );
        self.query_set = new;
        self.version += 1;
        text
    }

    /// Another device's edit of the `at`th document the deployment lists: it moves to the top of
    /// the list, and the watch of each held page listing it answers the change. The frame, once
    /// a held page lists it.
    pub(super) fn edit(&mut self, at: usize) -> Option<CoreInput<'static>> {
        let newest = self.docs.first().map_or(0, |doc| doc.updated) + 1;
        let mut doc = self.docs.remove(at);
        doc.updated = newest;
        self.docs.insert(0, doc);
        let id = self.docs[0].id.clone();
        let mut updates = Vec::new();
        for held in &mut self.held {
            let Some(query) = held.query.filter(|_| held.members.contains(&id)) else {
                continue;
            };
            let mut page = Page::default();
            page.doc(&self.docs[0]);
            let members: Vec<&Doc> = held
                .members
                .iter()
                .filter_map(|member| self.docs.iter().find(|doc| &doc.id == member))
                .collect();
            let summaries: Vec<String> = members.iter().map(|doc| Page::summary(doc)).collect();
            page.result = format!(
                r#"{{"page":[{}],"isDone":false,"continueCursor":"{}","pageStatus":null,"splitCursor":null}}"#,
                summaries.join(","),
                Page::after(members.last().copied())
            );
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                page.watched(&held.id, held.base)
            ));
            held.base += 1;
        }
        if updates.is_empty() {
            return None;
        }
        let set = self.query_set;
        let text = self.transition(set, &updates);
        Some(CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        })
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: Json = serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let query = change["queryId"].as_u64().unwrap_or(0);
                    if change["type"] != "Add" {
                        for held in &mut self.held {
                            if held.query == Some(query) {
                                held.query = None;
                            }
                        }
                        continue;
                    }
                    let request = &change["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("identity") => format!(
                            r#"{{"contractId":"{}","identityKey":"","identity":null,"epoch":null,"deployment":{{"name":"played","class":"s16","region":null}}}}"#,
                            request["contractIds"][0].as_str().unwrap_or("")
                        ),
                        Some("watch") => {
                            let id = request["pageId"].as_str().unwrap_or("");
                            let base =
                                self.held
                                    .iter_mut()
                                    .find(|held| held.id == id)
                                    .map_or(0, |held| {
                                        held.query = Some(query);
                                        held.base
                                    });
                            format!(
                                r#"{{"pageId":"{id}","removed":[],"base":{base},"changes":[],"merge":[],"files":[]}}"#
                            )
                        }
                        Some("open") => {
                            let opens = request["opens"].as_array().map_or(&[][..], Vec::as_slice);
                            let pages: Vec<String> = opens
                                .iter()
                                .map(|open| {
                                    self.page(open["functionName"].as_str().unwrap_or(""), open)
                                })
                                .collect();
                            let groups = vec![r#"{"pages":[{"at":0}]}"#; pages.len()];
                            format!(
                                r#"{{"pages":[{}],"registration":{{"groups":[{}]}},"opened":[]}}"#,
                                pages.join(","),
                                groups.join(",")
                            )
                        }
                        other => return Err(format!("the played deployment has no {other:?}")),
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                Ok(Some(self.transition(new, &updates)))
            }
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let id = frame["requestId"].as_u64().unwrap_or(0);
                let result = match request["kind"].as_str() {
                    Some("hold") => self.hold(request),
                    Some("close") => {
                        let closed: Vec<String> = request["pageIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|page| {
                                self.held
                                    .retain(|held| Some(held.id.as_str()) != page.as_str());
                                format!(r#"{{"pageId":{page},"closed":true}}"#)
                            })
                            .collect();
                        format!(r#"{{"pages":[{}]}}"#, closed.join(","))
                    }
                    Some("ack") => format!(
                        r#"{{"acknowledged":{}}}"#,
                        request["pages"].as_array().map_or(0, Vec::len)
                    ),
                    Some("batch") => self.batch(request),
                    other => {
                        return Err(format!("the played deployment has no {other:?} mutation"))
                    }
                };
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                )))
            }
            _ => Ok(None),
        }
    }

    /// Holds each page a registration names, under an id of its own.
    fn hold(&mut self, request: &Json) -> String {
        let mut held = Vec::new();
        for group in request["registration"]["groups"]
            .as_array()
            .into_iter()
            .flatten()
        {
            self.pages += 1;
            let id = format!("pg{}", self.pages);
            let members = group["pages"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|page| page["members"].as_array().into_iter().flatten())
                .filter_map(|member| member["id"].as_str().map(str::to_owned))
                .collect();
            held.push(Held {
                id,
                members,
                query: None,
                base: 0,
            });
        }
        let named: Vec<String> = held
            .iter()
            .map(|held| format!(r#"{{"pageId":"{}"}}"#, held.id))
            .collect();
        self.held.extend(held);
        format!(r#"{{"held":[{}]}}"#, named.join(","))
    }

    /// Each record of a push applied, its inserts given the deployment's ids.
    fn batch(&mut self, request: &Json) -> String {
        let mut answers = Vec::new();
        for record in request["records"].as_array().into_iter().flatten() {
            let inserts: Vec<String> = record["inserts"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|insert| {
                    let table = insert["table"].as_str().unwrap_or("");
                    let number = match table {
                        "documents" => DOCUMENTS,
                        "meta" => META,
                        _ => BLOCKS,
                    };
                    self.inserted += 1;
                    format!(
                        r#"{{"ordinal":{},"table":"{table}","id":"{}"}}"#,
                        insert["ordinal"].as_u64().unwrap_or(0),
                        hosted(number, self.inserted)
                    )
                })
                .collect();
            answers.push(format!(
                r#"{{"outcome":"none","readyThrough":{},"rows":[],"effects":{{"inserts":[{}],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                self.records,
                inserts.join(",")
            ));
            self.records += 1;
        }
        let pins = request["pins"].as_array().map_or(0, Vec::len);
        format!(
            r#"{{"answers":[{}],"pinned":[{}]}}"#,
            answers.join(","),
            vec!["null"; pins].join(",")
        )
    }

    fn doc(&self, id: &str) -> Option<&Doc> {
        self.docs.iter().find(|doc| doc.id == id)
    }

    pub(super) fn block(&self, id: &str) -> Option<&str> {
        self.doc(id).map(|doc| doc.block.as_str())
    }

    /// The range of `rows`, by id in index order, an open reads: from past its boundary or its
    /// cursor's row to its pinned end, or `numItems` rows when it pins none.
    fn bounds(open: &Json, rows: &[&str]) -> (usize, usize) {
        let args = &open["args"];
        let cursor: Option<Json> = args["paginationOpts"]["cursor"]
            .as_str()
            .and_then(|cursor| serde_json::from_str(cursor).ok());
        let after = open["boundary"]["rowId"].as_str().or_else(|| {
            cursor
                .as_ref()
                .and_then(|cursor| cursor["k"].as_array()?.last()?[0].as_str())
        });
        let at = |row: &str| rows.iter().position(|id| *id == row);
        let from = after.and_then(at).map_or(0, |at| at + 1);
        let items = usize::try_from(args["paginationOpts"]["numItems"].as_u64().unwrap_or(32))
            .unwrap_or(32);
        let to = match open.get("end") {
            None => from + items,
            Some(Json::Null) => rows.len(),
            Some(end) => end["rowId"].as_str().and_then(at).map_or(from, |at| at + 1),
        }
        .clamp(from, rows.len());
        (from, to)
    }

    /// The page `open` reads of `function`.
    fn page(&self, function: &str, open: &Json) -> String {
        let args = &open["args"];
        let id = args["id"].as_str().unwrap_or("");
        let mut page = Page::default();
        match function {
            "documents:list" | "documents:search" => {
                let word = args["query"].as_str();
                let matching: Vec<&Doc> = self
                    .docs
                    .iter()
                    .filter(|doc| word.is_none_or(|word| doc.title.contains(word)))
                    .collect();
                let ids: Vec<&str> = matching.iter().map(|doc| doc.id.as_str()).collect();
                let (from, to) = Self::bounds(open, &ids);
                let docs = matching.get(from..to).unwrap_or(&[]);
                for doc in docs {
                    page.doc(doc);
                }
                page.result = format!(
                    r#"{{"page":[{}],"isDone":{},"continueCursor":"{}","pageStatus":null,"splitCursor":null}}"#,
                    docs.iter()
                        .map(|doc| Page::summary(doc))
                        .collect::<Vec<_>>()
                        .join(","),
                    to == matching.len(),
                    Page::after(docs.last().copied())
                );
            }
            "documents:read" => {
                let seeded = args["prefix"]
                    .as_str()
                    .and_then(|prefix| prefix.strip_prefix("seed-"))
                    .and_then(|at| at.parse::<usize>().ok());
                let docs: Vec<&Doc> = match seeded {
                    Some(at) => self.docs.iter().skip(at * SEED).take(SEED).collect(),
                    None => self.doc(id).into_iter().collect(),
                };
                for doc in &docs {
                    page.doc(doc);
                }
                page.result = format!(
                    "[{}]",
                    docs.iter()
                        .map(|doc| Page::summary(doc))
                        .collect::<Vec<_>>()
                        .join(",")
                );
            }
            "documents:outline" => {
                if let Some(doc) = self.doc(id) {
                    page.doc(doc);
                }
                "[]".clone_into(&mut page.result);
            }
            "documents:blocks" => self.blocks(id, open, &mut page),
            "meta:get" => {
                page.result = self.doc(id).map_or_else(
                    || "null".to_owned(),
                    |doc| {
                        page.meta(doc);
                        r#"{"likes":0,"tags":[]}"#.to_owned()
                    },
                );
            }
            "review:get" => {
                page.result = self.doc(id).map_or_else(
                    || "null".to_owned(),
                    |doc| {
                        page.doc(doc);
                        r#"{"status":"draft","reviewer":null}"#.to_owned()
                    },
                );
            }
            _ => "null".clone_into(&mut page.result),
        }
        page.opened(function)
    }
    fn blocks(&self, id: &str, open: &Json, page: &mut Page) {
        let newest = self.docs.first().filter(|doc| doc.id == id);
        let Some(doc) = newest else {
            if let Some(doc) = self.doc(id) {
                page.block(doc, &doc.block, doc.created);
            }
            r#"{"page":[],"isDone":true,"continueCursor":"end","pageStatus":null,"splitCursor":null}"#.clone_into(&mut page.result);
            return;
        };
        let ids: Vec<&str> = self.blocks.iter().map(|block| block.id.as_str()).collect();
        let (from, to) = Self::bounds(open, &ids);
        let blocks = self.blocks.get(from..to).unwrap_or(&[]);
        for block in blocks {
            page.block(doc, &block.id, block.created);
        }
        page.result = format!(
            r#"{{"page":[{}],"isDone":{},"continueCursor":"{}","pageStatus":null,"splitCursor":null}}"#,
            blocks
                .iter()
                .map(|block| Page::row(doc, block))
                .collect::<Vec<_>>()
                .join(","),
            to == self.blocks.len(),
            blocks.last().map_or_else(
                || "end".to_owned(),
                |block| format!(
                    r#"{{\"k\":[[{}],[\"{}\"]],\"x\":true}}"#,
                    block.created, block.id
                )
            )
        );
    }
}

/// One page's answer: its members, their bodies and fields, and its result.
#[derive(Default)]
struct Page {
    members: Vec<String>,
    changes: Vec<String>,
    hashes: Vec<String>,
    merge: Vec<String>,
    result: String,
}

impl Page {
    fn doc(&mut self, doc: &Doc) {
        let id = &doc.id;
        self.members
            .push(format!(r#"{{"table":"documents","rowId":"{id}"}}"#));
        self.changes.push(format!(
            r#"{{"table":"documents","rowId":"{id}","fields":{{"_creationTime":{},"slug":"{}","updatedAt":{}}}}}"#,
            doc.created, doc.slug, doc.updated
        ));
        self.hashes
            .push(format!("d{}-{}", doc.created, doc.updated));
        for (field, kind) in [("title", "text"), ("body", "doc")] {
            self.merge.push(format!(
                r#"{{"table":"documents","rowId":"{id}","field":"{field}","kind":"{kind}","ref":"{field}-{}","seq":0}}"#,
                doc.created
            ));
        }
    }

    fn block(&mut self, doc: &Doc, id: &str, created: u64) {
        self.members
            .push(format!(r#"{{"table":"blocks","rowId":"{id}"}}"#));
        self.changes.push(format!(
            r#"{{"table":"blocks","rowId":"{id}","fields":{{"_creationTime":{created},"documentId":"{}","props":{PROPS},"type":"paragraph"}}}}"#,
            doc.id
        ));
        self.hashes.push(format!("b{created}"));
        for (field, kind) in [("content", "text"), ("children", "doc")] {
            self.merge.push(format!(
                r#"{{"table":"blocks","rowId":"{id}","field":"{field}","kind":"{kind}","ref":"{field}-{created}","seq":0}}"#
            ));
        }
    }

    fn row(doc: &Doc, block: &Block) -> String {
        format!(
            r#"{{"_creationTime":{},"_id":"{}","children":{{}},"content":{{"marks":[],"text":""}},"documentId":"{}","props":{PROPS},"type":"paragraph"}}"#,
            block.created, block.id, doc.id
        )
    }

    fn meta(&mut self, doc: &Doc) {
        let id = &doc.meta;
        self.members
            .push(format!(r#"{{"table":"meta","rowId":"{id}"}}"#));
        self.changes.push(format!(
            r#"{{"table":"meta","rowId":"{id}","fields":{{"_creationTime":{},"documentId":"{}"}}}}"#,
            doc.created, doc.id
        ));
        self.hashes.push(format!("m{}", doc.created));
        for (field, kind) in [("likes", "count"), ("tags", "set")] {
            self.merge.push(format!(
                r#"{{"table":"meta","rowId":"{id}","field":"{field}","kind":"{kind}","ref":"{field}-{}","seq":0}}"#,
                doc.created
            ));
        }
    }

    /// The deployment's cursor after `doc` in the list's index (`updatedAt`, `_creationTime`,
    /// `_id`), as `server/position.ts` writes one, quoted for a JSON string: the device positions
    /// a page's end by it.
    fn after(doc: Option<&Doc>) -> String {
        doc.map_or_else(
            || "end".to_owned(),
            |doc| {
                format!(
                    r#"{{\"k\":[[{}],[{}],[\"{}\"]],\"x\":true}}"#,
                    doc.updated, doc.created, doc.id
                )
            },
        )
    }

    /// A document's summary as the deployment's run returns it, its title inline.
    fn summary(doc: &Doc) -> String {
        format!(
            r#"{{"_creationTime":{},"_id":"{}","slug":"{}","title":"{}","updatedAt":{}}}"#,
            doc.created, doc.id, doc.slug, doc.title, doc.updated
        )
    }

    fn opened(&self, function: &str) -> String {
        format!(
            r#"{{"base":0,"members":[{}],"changes":[{}],"plain":{},"merge":[{}],"files":[],"result":{},"resultRows":[],"resultFields":[],"resultHash":"{function}"}}"#,
            self.members.join(","),
            self.changes.join(","),
            super::super::driver::hashes(&self.hashes),
            self.merge.join(","),
            self.result,
        )
    }

    /// A watch's answer of page `id` at `base`: the rows it changed, and its result.
    fn watched(&self, id: &str, base: i64) -> String {
        format!(
            r#"{{"pageId":"{id}","removed":[],"base":{base},"changes":[{}],"plain":{},"merge":[{}],"files":[],"result":{},"resultRows":[],"resultFields":[],"resultHash":"edit-{base}"}}"#,
            self.changes.join(","),
            super::super::driver::hashes(&self.hashes),
            self.merge.join(","),
            self.result,
        )
    }
}
