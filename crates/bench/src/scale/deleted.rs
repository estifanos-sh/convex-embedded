//! `deleted <pack> [dir]`: a list whose rows the deployment deleted, answered again on a reopened
//! store, the core driven as a host drives it and the deployment played in process, at `n` and
//! `10n`:
//!
//! A store holds a list's first page over the first `n` of `n + KEPT` notes, each disclosing its
//! text, and a query that reads the first note by id, disclosing its plain text and its rich text
//! only as a manifest; the app closes with both. The deployment deletes the page's `n` notes,
//! closing the page that read the first, and the device reopens without asking that query again:
//! its result stays, still listing the note (docs/spec/sync/pages.yaml, Closing). The list's run on
//! the device reads that note, whose rich text no page will ever load, and throws
//! `EMBEDDED_FIELD_PENDING`, which online answers the deployment's copy all the same
//! (docs/spec/queries/watches.yaml, Throws); and the held page, pinned at a note the deployment
//! deleted, holds none of the notes that stand, so the reloaded first page opens again and ends
//! in the deployment's new page (docs/spec/queries/pagination.yaml, Reloaded).
//!
//! - `listed after a mass delete`: the list's first page answers the [`KEPT`] notes the
//!   deployment still holds.
//! - `reopen work`: the store's lookups and scans from the reopen until that answer, which grow
//!   with the deleted notes and never with their square.
//! - `woken page online`: the list's publications from the reopen, connected, are loading until
//!   the deployment's page lands and then its answers, never the store's page of the deleted notes
//!   (docs/spec/sync/pages.yaml, `CatchUp`; docs/spec/queries/watches.yaml, Online).
//! - `woken page reconnected`: reopened offline, the list answers the store's page, the device's
//!   whole truth, and once the network is up keeps it until the deployment's page lands, never
//!   loading between (docs/spec/queries/watches.yaml, Online).
//! - `empty page not done`: a list whose first page the deployment answers holding no row and not
//!   done, as a filter that skipped every row its read took does, answers not done and opens one
//!   page, never a second pinned at the range's end (docs/spec/queries/pagination.yaml, Short).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, RemoteOptions, Reply};
use kernel::Core;
use value::{Object, Value};

use super::device::{now, place, request};

/// The notes past the first page, which the deployment keeps.
const KEPT: usize = 3;
const RUN: &str = "r";

/// The deployment the core speaks to: `notes` rows by creation order, of which `alive` stand, a
/// page opened over the first `size` unless it names its end, and the pages each hold
/// registered, by page id.
struct Deployment {
    size: usize,
    alive: Vec<bool>,
    /// Each note's position, by its id.
    index: BTreeMap<String, usize>,
    version: (u64, u64),
    /// The timestamp the connected device last saw, which its next transition starts at.
    seen: u64,
    socket: u32,
    pages: BTreeMap<String, Held>,
    holds: u32,
    /// Whether every page holds no row, its read skipping each.
    filtered: bool,
    opens: usize,
}

/// A page the deployment holds: its function, the note it ends at, its base, and the rows its
/// device acknowledged.
struct Held {
    function: String,
    /// The one note a page that reads a note by id holds.
    note: Option<usize>,
    end: usize,
    base: i64,
    members: Vec<usize>,
}

impl Deployment {
    fn new(size: usize, filtered: bool) -> Self {
        Self {
            size,
            alive: vec![true; size + KEPT],
            index: (0..size + KEPT).map(|at| (Self::id(at), at)).collect(),
            version: (0, 0),
            seen: 0,
            socket: 0,
            pages: BTreeMap::new(),
            holds: 0,
            filtered,
            opens: 0,
        }
    }

    fn id(at: usize) -> String {
        super::store::convex_id(at)
    }

    /// The rows a page ending at the note `end` returns now: the standing notes up to it, which
    /// it counts to its end's position whether or not that note stands.
    fn rows(&self, end: usize) -> Vec<usize> {
        if self.filtered {
            return Vec::new();
        }
        (0..=end).filter(|at| self.alive[*at]).collect()
    }

    /// Where an open's page ends: at the note its pinned `end` names, at the last standing note
    /// when it pins the range's end, else at the `size`th note that stands.
    fn end(&self, open: &serde_json::Value) -> usize {
        match &open["end"] {
            serde_json::Value::Null if open.get("end").is_some() => (0..self.alive.len())
                .rfind(|at| self.alive[*at])
                .unwrap_or(0),
            end => end["rowId"]
                .as_str()
                .and_then(|id| self.index.get(id).copied())
                .unwrap_or_else(|| self.first()),
        }
    }

    /// Where an unpinned page ends: at the `size`th note that stands.
    fn first(&self) -> usize {
        (0..self.alive.len())
            .filter(|at| self.alive[*at])
            .take(self.size)
            .last()
            .unwrap_or(0)
    }

    /// The list page's result: its items name each note's text length inline, splicing no row, so
    /// the result is the skeleton whole.
    fn result(function: &str, rows: &[usize], end: usize) -> String {
        let items = rows
            .iter()
            .map(|at| format!(r#"{{"_id":"{}","length":0}}"#, Self::id(*at)))
            .collect::<Vec<_>>();
        format!(
            r#""result":{{"page":[{}],"isDone":false,"continueCursor":"{}","pageStatus":null,"splitCursor":null}},"resultRows":[],"resultFields":[],"resultHash":"{function}:{}""#,
            items.join(","),
            Self::cursor(end),
            rows.len()
        )
    }

    /// The deployment's cursor at the note `end` (`server/position.ts`): its index key past the
    /// read's equality on `run`, its creation time and its id.
    fn cursor(end: usize) -> String {
        format!(r#"{{\"k\":[[{end}],[\"{}\"]],\"x\":true}}"#, Self::id(end))
    }

    /// The note `at`'s fields as a page discloses them: `ready` held at seq 0, so the device
    /// holds it, the others only as manifests.
    fn disclosed(at: usize, ready: &str) -> String {
        let id = Self::id(at);
        ["body", "plain", "doc"]
            .iter()
            .map(|field| {
                let disclosed = if *field == ready {
                    r#""seq":0,"cap":"00112233445566778899aabbccddeeff""#
                } else {
                    r#""lazy":true"#
                };
                format!(r#"{{"field":"{field}","ref":"{id}-{field}",{disclosed}}}"#)
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The page of `notes:text` over the note `at`: the note whole, its plain text ready and its
    /// rich text only a manifest, as a query that reads one field of it discloses it.
    fn note(at: usize) -> String {
        let id = Self::id(at);
        format!(
            r#"{{"base":0,"members":[{{"table":"notes","rowId":"{id}"}}],"changes":[{{"table":"notes","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}"}},"merge":[{}]}}],"files":[],"result":[null],"resultRows":[{{"path":"/0","table":"notes","rowId":"{id}"}}],"resultFields":[],"resultHash":"notes:text:{at}"}}"#,
            Self::disclosed(at, "plain"),
        )
    }

    /// An open's or a re-run's page of `function`, every member whole.
    fn page(&self, function: &str, base: i64, end: usize) -> String {
        let rows = self.rows(end);
        let members = rows
            .iter()
            .map(|at| format!(r#"{{"table":"notes","rowId":"{}"}}"#, Self::id(*at)))
            .collect::<Vec<_>>();
        let changes = rows
            .iter()
            .map(|at| {
                format!(
                    r#"{{"table":"notes","rowId":"{}","fields":{{"_creationTime":{at},"run":"{RUN}"}},"merge":[{}]}}"#,
                    Self::id(*at),
                    Self::disclosed(*at, "body")
                )
            })
            .collect::<Vec<_>>();
        format!(
            r#"{{"base":{base},"members":[{}],"changes":[{}],"files":[],{}}}"#,
            members.join(","),
            changes.join(","),
            Self::result(function, &rows, end)
        )
    }

    /// A watch's answer for `page_id`: the rows it no longer returns against the members its
    /// device acknowledged, with the result again when they changed.
    fn watched(&self, page_id: &str) -> String {
        let Some(held) = self.pages.get(page_id) else {
            return format!(r#"{{"pageId":"{page_id}","closed":true}}"#);
        };
        let rows = self.rows(held.end);
        let removed = held
            .members
            .iter()
            .filter(|at| !rows.contains(at))
            .map(|at| format!(r#"{{"table":"notes","rowId":"{}"}}"#, Self::id(*at)))
            .collect::<Vec<_>>();
        let result = if removed.is_empty() {
            String::new()
        } else {
            format!(",{}", Self::result(&held.function, &rows, held.end))
        };
        format!(
            r#"{{"pageId":"{page_id}","base":{},"changes":[],"removed":[{}],"files":[]{result}}}"#,
            held.base,
            removed.join(",")
        )
    }

    /// The deployment's reply to the frame `message`, if it sends one.
    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    if add["type"] != "Add" {
                        continue;
                    }
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("open") => {
                            self.opens += request["opens"].as_array().map_or(0, Vec::len);
                            self.opened(request)
                        }
                        Some("rerun") => {
                            let page_id = request["pageId"].as_str().unwrap_or("");
                            let base = request["base"].as_i64().unwrap_or(0) + 2;
                            let (function, end) =
                                self.pages.get(page_id).map_or((String::new(), 0), |held| {
                                    (held.function.clone(), held.end)
                                });
                            format!(
                                r#"{{"pages":[{}],"registration":{{"groups":[{{"pages":[{{"at":0,"query":"{function}","end":{end}}}]}}]}}}}"#,
                                self.page(&function, base, end)
                            )
                        }
                        Some("watch") => self.watched(request["pageId"].as_str().unwrap_or("")),
                        _ => continue,
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let (set, ts) = self.version;
                let seen = std::mem::replace(&mut self.seen, ts + 1);
                self.version = (new, ts + 1);
                Ok(Some(format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    super::driver::timestamp(seen),
                    super::driver::timestamp(ts + 1),
                    updates.join(",")
                )))
            }
            Some("Mutation") => {
                let id = frame["requestId"].as_u64().unwrap_or(0);
                let request = &frame["args"][0]["request"];
                let result = match request["kind"].as_str() {
                    Some("hold") => self.hold(request),
                    Some("close") => {
                        let closed = request["pageIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|page| {
                                if let Some(page) = page.as_str() {
                                    self.pages.remove(page);
                                }
                                format!(r#"{{"pageId":{page},"closed":true}}"#)
                            })
                            .collect::<Vec<_>>();
                        format!(r#"{{"pages":[{}]}}"#, closed.join(","))
                    }
                    Some("ack") => self.acknowledged(request),
                    Some("batch") => {
                        let pins = request["pins"].as_array().map_or(0, Vec::len);
                        format!(
                            r#"{{"answers":[],"pinned":[{}]}}"#,
                            vec!["null"; pins].join(",")
                        )
                    }
                    _ => return Ok(None),
                };
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                )))
            }
            _ => Ok(None),
        }
    }

    /// An open's pages, each registered with what the deployment holds it by: the note a query
    /// reads by id, else the note its page ends at.
    fn opened(&self, request: &serde_json::Value) -> String {
        let mut pages = Vec::new();
        let mut groups = Vec::new();
        for open in request["opens"].as_array().into_iter().flatten() {
            let function = open["functionName"].as_str().unwrap_or("");
            if let Some(at) = open["args"]["id"]
                .as_str()
                .and_then(|id| self.index.get(id).copied())
            {
                pages.push(Self::note(at));
                groups.push(format!(
                    r#"{{"pages":[{{"at":0,"query":"{function}","note":{at}}}]}}"#
                ));
                continue;
            }
            let end = self.end(open);
            pages.push(self.page(function, 0, end));
            groups.push(format!(
                r#"{{"pages":[{{"at":0,"query":"{function}","end":{end}}}]}}"#
            ));
        }
        format!(
            r#"{{"pages":[{}],"registration":{{"groups":[{}]}}}}"#,
            pages.join(","),
            groups.join(",")
        )
    }

    /// Takes up the members each acknowledged page returns now, at the base after its own.
    fn acknowledged(&mut self, request: &serde_json::Value) -> String {
        let pages = request["pages"].as_array().cloned().unwrap_or_default();
        for page in &pages {
            let page_id = page["pageId"].as_str().unwrap_or("");
            let Some(end) = self.pages.get(page_id).map(|held| held.end) else {
                continue;
            };
            let rows = self.rows(end);
            if let Some(held) = self.pages.get_mut(page_id) {
                held.base = page["base"].as_i64().unwrap_or(0) + 1;
                held.members = rows;
            }
        }
        format!(
            r#"{{"acknowledged":{},"pinned":[{}]}}"#,
            pages.len(),
            vec!["null"; request["pins"].as_array().map_or(0, Vec::len)].join(",")
        )
    }

    /// Holds each page a `hold` registers, at the base and with the members its group names.
    fn hold(&mut self, request: &serde_json::Value) -> String {
        let mut held = Vec::new();
        for group in request["registration"]["groups"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let page = &group["pages"][0];
            let page_id = if let Some(replaced) = group["replaces"].as_str() {
                replaced.to_owned()
            } else {
                self.holds += 1;
                format!("pg{}", self.holds)
            };
            let end = page["end"]
                .as_u64()
                .and_then(|end| usize::try_from(end).ok())
                .unwrap_or_else(|| self.first());
            let note = page["note"]
                .as_u64()
                .and_then(|note| usize::try_from(note).ok());
            self.pages.insert(
                page_id.clone(),
                Held {
                    function: page["query"].as_str().unwrap_or("").to_owned(),
                    note,
                    end,
                    base: page["base"].as_i64().unwrap_or(0),
                    members: note.map_or_else(|| self.rows(end), |note| vec![note]),
                },
            );
            held.push(format!(r#"{{"pageId":"{page_id}"}}"#));
        }
        super::driver::holding(&held.join(","), request)
    }
}

/// A core over the placed pack and its store, the deployment answering every frame it sends.
struct Device {
    core: Core,
    step: u32,
    call: u32,
    /// The last answer the core published for each watch.
    published: BTreeMap<u32, Option<CoreAnswer>>,
    shown: BTreeMap<u32, Vec<Result<usize, String>>>,
    faults: Vec<String>,
}

impl Device {
    fn open(
        db: &str,
        root: &str,
        deployment: &mut Deployment,
        online: bool,
    ) -> Result<Self, String> {
        deployment.version.0 = 0;
        deployment.seen = 0;
        let core = Core::open(db, "", "", [7; 32], now(1)).map_err(|error| error.to_string())?;
        let mut device = Self {
            core,
            step: 1,
            call: 0,
            published: BTreeMap::new(),
            shown: BTreeMap::new(),
            faults: Vec::new(),
        };
        let install = device.next();
        let start = device.next();
        device.drive(
            vec![CoreInput::Install {
                call: install,
                root: root.to_owned(),
                files: Vec::new(),
                icu: None,
                key: None,
                cache: None,
            }],
            deployment,
        )?;
        let mut inputs = Vec::new();
        if !online {
            inputs.push(CoreInput::Network { online });
        }
        inputs.extend([
            CoreInput::Jobs { local: true },
            CoreInput::Start {
                call: start,
                options: RemoteOptions {
                    url: "http://127.0.0.1:9".to_owned(),
                    convex_client_header: None,
                    schema_hash: String::new(),
                    module_graph_hash: String::new(),
                    contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
                },
            },
        ]);
        device.drive(inputs, deployment)?;
        Ok(device)
    }

    const fn next(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    /// Hands the core `inputs`, then runs it and answers its frames until both idle.
    fn drive(
        &mut self,
        mut inputs: Vec<CoreInput<'static>>,
        deployment: &mut Deployment,
    ) -> Result<(), String> {
        for _ in 0..100_000 {
            self.step += 1;
            let reply = self.core.run(now(self.step), std::mem::take(&mut inputs));
            let mut effects = Vec::new();
            let busy = Reply::decode(&reply, &mut |input| {
                let busy = input.bool()?;
                if input.bool()? {
                    input.f64()?;
                }
                while !input.rest().is_empty() {
                    effects.push(CoreEffect::decode(input)?);
                }
                Ok(busy)
            })
            .map_err(|failure| failure.message)?;
            for effect in effects {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        deployment.socket = socket;
                        inputs.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        if let Some(text) = deployment.reply(&message)? {
                            inputs.push(CoreInput::Frame {
                                socket: deployment.socket,
                                text: text.into(),
                            });
                        }
                    }
                    CoreEffect::Publish {
                        watch,
                        answer,
                        edits,
                        puts,
                        ..
                    } => {
                        let answer = match (answer, edits, self.published.get(&watch)) {
                            (
                                None,
                                Some(edits),
                                Some(Some(CoreAnswer::Returned { value: held })),
                            ) => Some(CoreAnswer::Returned {
                                value: super::edited::apply(
                                    held,
                                    &edits,
                                    puts.as_deref().unwrap_or_default(),
                                )
                                .map_err(|refusal| refusal.expected.to_owned())?,
                            }),
                            (answer, ..) => answer,
                        };
                        self.shown
                            .entry(watch)
                            .or_default()
                            .push(Self::count(answer.as_ref()));
                        self.published.insert(watch, answer);
                    }
                    CoreEffect::Trace { span, error } => {
                        self.faults.push(format!("{span}: {error}"));
                    }
                    _ => {}
                }
            }
            if !busy && inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    fn watch(&mut self, watch: u32, name: &str, deployment: &mut Deployment) -> Result<(), String> {
        let mut options = Object::new();
        options.insert(
            "numItems",
            Value::Float64(f64::from(
                u32::try_from(deployment.size).unwrap_or(u32::MAX),
            )),
        );
        options.insert("cursor", Value::Null);
        let mut args = Object::new();
        args.insert("run", Value::String(RUN.to_owned()));
        args.insert("paginationOpts", Value::Object(options));
        self.drive(
            vec![CoreInput::Watch {
                watch,
                provider: 0,
                request: request(CallKind::Query, name, &Value::Object(args)),
                hosted: true,
            }],
            deployment,
        )
    }

    /// Watches the note `at`'s plain text, which reads it whole but its rich text.
    fn text(&mut self, watch: u32, at: usize, deployment: &mut Deployment) -> Result<(), String> {
        let mut args = Object::new();
        args.insert("id", Value::String(Deployment::id(at)));
        args.insert("plain", Value::Boolean(true));
        self.drive(
            vec![CoreInput::Watch {
                watch,
                provider: 0,
                request: request(CallKind::Query, "notes:text", &Value::Object(args)),
                hosted: true,
            }],
            deployment,
        )
    }

    /// Whether the list's last publication answered done.
    fn done(&self, watch: u32) -> Option<bool> {
        match self.published.get(&watch) {
            Some(Some(CoreAnswer::Returned { value })) => {
                match Value::decode(value).ok()?.get("isDone") {
                    Some(Value::Boolean(done)) => Some(*done),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// How many notes the list's last publication answered, or why it did not.
    fn listed(&self, watch: u32) -> Result<usize, String> {
        self.published.get(&watch).map_or_else(
            || Err("published nothing".to_owned()),
            |answer| Self::count(answer.as_ref()),
        )
    }

    fn count(answer: Option<&CoreAnswer>) -> Result<usize, String> {
        match answer {
            None => Err("loading".to_owned()),
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .ok()
                .and_then(|value| {
                    value
                        .get("page")
                        .and_then(Value::as_array)
                        .map(<[Value]>::len)
                })
                .ok_or_else(|| "answered no page".to_owned()),
            Some(other) => Err(format!("{other:?}")),
        }
    }
}

/// The list's answers once the store reopens after the deployment deleted the page's `n` notes.
fn reopen(pack: &str, dir: &Path, n: usize, online: bool) -> Result<Reopened, String> {
    let path = dir.join(format!("deleted-{n}-{online}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n, false);
    {
        let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
        device.watch(1, "notes:list", &mut deployment)?;
        device
            .listed(1)
            .map_err(|why| format!("the list before the delete: {why}"))?;
        device.text(2, 0, &mut deployment)?;
        device
            .core
            .close(now(device.step + 1))
            .map_err(|error| error.to_string())?;
    }
    for alive in &mut deployment.alive[..n] {
        *alive = false;
    }
    deployment.pages.retain(|_, held| held.note.is_none());
    let mut device = Device::open(&db, &placed.root, &mut deployment, online)?;
    device.watch(1, "notes:list", &mut deployment)?;
    if !online {
        device.drive(vec![CoreInput::Network { online: true }], &mut deployment)?;
    }
    let work = device.core.store_operations();
    let listed = device.listed(1).map_err(|why| {
        let faults = device.faults.join("; ");
        format!(
            "{why}{}",
            if faults.is_empty() {
                String::new()
            } else {
                format!(" ({faults})")
            }
        )
    });
    let shown = device.shown.remove(&1).unwrap_or_default();
    Ok((listed, work, shown))
}

type Reopened = (Result<usize, String>, u64, Vec<Result<usize, String>>);

type Shown = [Result<usize, String>];

/// Whether the list answered done over a filtered deployment, and the pages opened for it.
fn short(pack: &str, dir: &Path, n: usize) -> Result<(Option<bool>, usize), String> {
    let path = dir.join(format!("short-{n}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n, true);
    let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
    device.watch(1, "notes:list", &mut deployment)?;
    Ok((device.done(1), deployment.opens))
}

fn unstale(
    id: &str,
    name: &str,
    (n, (small, large)): (u64, (&Shown, &Shown)),
    stale: impl Fn(&Shown) -> usize,
) -> bool {
    let counted = |shown: &Shown| u64::try_from(stale(shown)).unwrap_or(u64::MAX);
    let named = |shown: &Shown| {
        shown
            .iter()
            .map(|listed| {
                listed
                    .as_ref()
                    .map_or_else(Clone::clone, ToString::to_string)
            })
            .collect::<Vec<_>>()
            .join(" > ")
    };
    let (small_stale, large_stale) = (counted(small), counted(large));
    let pass = small_stale == 0 && large_stale == 0;
    println!(
        "{}",
        super::gate(
            id,
            name,
            &format!("stale answers ({}; {})", named(small), named(large)),
            (n, 10 * n),
            (small_stale, large_stale),
            "= 0",
            pass
        )
    );
    pass
}

fn woken(n: u64, [small, large, small_offline, large_offline]: [&Shown; 4]) -> bool {
    let woken = unstale(
        "L3",
        "woken page online",
        (n, (small, large)),
        |shown: &Shown| {
            shown
                .iter()
                .filter(|listed| listed.as_ref().is_ok_and(|count| *count > KEPT))
                .count()
        },
    );
    let reconnected = unstale(
        "L4",
        "woken page reconnected",
        (n, (small_offline, large_offline)),
        |shown: &Shown| {
            shown
                .iter()
                .skip_while(|listed| listed.is_err())
                .filter(|listed| listed.is_err())
                .count()
                + usize::from(!matches!(shown.last(), Some(Ok(KEPT))))
        },
    );
    woken && reconnected
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale deleted <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        std::path::PathBuf::from,
    );
    let n: u64 = 100;
    let reopened = [
        reopen(pack, &dir, 100, true),
        reopen(pack, &dir, 1000, true),
        reopen(pack, &dir, 100, false),
        reopen(pack, &dir, 1000, false),
    ];
    let [small, large, small_offline, large_offline] = match reopened {
        [Ok(small), Ok(large), Ok(small_offline), Ok(large_offline)] => {
            [small, large, small_offline, large_offline]
        }
        [Err(error), ..] | [_, Err(error), ..] | [_, _, Err(error), _] | [.., Err(error)] => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let woken = woken(n, [&small.2, &large.2, &small_offline.2, &large_offline.2]);
    let answered = |listed: &Result<usize, String>| -> (u64, String) {
        match listed {
            Ok(count) => (
                u64::try_from(*count).unwrap_or(u64::MAX),
                format!("{count} notes"),
            ),
            Err(why) => (0, why.clone()),
        }
    };
    let (small_count, small_why) = answered(&small.0);
    let (large_count, large_why) = answered(&large.0);
    let kept = u64::try_from(KEPT).unwrap_or(u64::MAX);
    let listed = small_count == kept && large_count == kept;
    println!(
        "{}",
        super::gate(
            "L1",
            "listed after a mass delete",
            &format!("notes answered ({small_why}; {large_why})"),
            (n, 10 * n),
            (small_count, large_count),
            &format!("= {KEPT}"),
            listed
        )
    );
    let linear = super::linear(
        "L1",
        "reopen work",
        "store lookups and scans",
        n,
        small.1,
        large.1,
    );
    let (small, large) = match (short(pack, &dir, 100), short(pack, &dir, 1000)) {
        (Ok(small), Ok(large)) => (small, large),
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let opened = small.1 == 1 && large.1 == 1 && small.0 == Some(false) && large.0 == Some(false);
    println!(
        "{}",
        super::gate(
            "L2",
            "empty page not done",
            &format!("pages opened (done {:?}; {:?})", small.0, large.0),
            (n, 10 * n),
            (
                u64::try_from(small.1).unwrap_or(u64::MAX),
                u64::try_from(large.1).unwrap_or(u64::MAX)
            ),
            "= 1, not done",
            opened
        )
    );
    if listed && linear && opened && woken {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
