//! `deleted <pack> [dir]`: a list whose rows the deployment deleted, answered again on a reopened
//! store, the core driven as a host drives it and the deployment played in process, at `n` and
//! `10n`:
//!
//! A store holds a list's first page over the first `n` of `n + KEPT` notes, each disclosing its
//! text, and a query that reads the first note by id, disclosing its plain text and its rich text
//! only as a manifest; the app closes with both. The deployment deletes the page's `n` notes, and
//! the device reopens without asking the query that read the first again:
//! its result stays, still listing the note (docs/spec/sync/pages.yaml, Closed). The list's run on
//! the device reads that note, whose rich text no page will ever load, and throws
//! `EMBEDDED_UNHELD`, which online answers the deployment's copy all the same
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
//! - `woken page reconnected`: reopened offline with no connection, the list's run reads the note
//!   whose rich text is only a manifest and is refused `EMBEDDED_UNHELD`
//!   (docs/spec/principles.yaml, Deterministic); once the network is up it loads, never refused,
//!   until the deployment's page lands, and an offline page it answered it keeps until then
//!   (docs/spec/queries/watches.yaml, Online).
//! - `empty page not done`: a list whose first page the deployment answers holding no row and not
//!   done, as a filter that skipped every row its read took does, answers not done and opens one
//!   page, never a second pinned at the range's end (docs/spec/queries/pagination.yaml, Short).
//! - `required field unheld`: a list over notes whose rich text no page carried or named, so the
//!   store holds no state of a required field, answers no untyped refusal: online it loads or
//!   answers the deployment's copy, and reopened offline its run is refused
//!   `EMBEDDED_UNHELD` (docs/spec/fields/disclosure.yaml, Absent).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Reply};
use kernel::Core;
use value::{Object, Value};

use super::device::{entropy, now, place, request};

/// The notes past the first page, which the deployment keeps.
const KEPT: usize = 3;
const RUN: &str = "r";

/// The deployment the core speaks to: `notes` rows by creation order, of which `alive` stand, and
/// a page opened over the first `size` unless it names its end.
struct Deployment {
    size: usize,
    alive: Vec<bool>,
    /// Each note's position, by its id.
    index: BTreeMap<String, usize>,
    version: (u64, u64),
    /// The timestamp the connected device last saw, which its next transition starts at.
    seen: u64,
    socket: u32,
    /// Whether every page holds no row, its read skipping each.
    filtered: bool,
    /// Whether a page's notes carry their plain text alone and name no other field.
    bare: bool,
    opens: usize,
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
            filtered,
            bare: false,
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
            end => end["cursor"]
                .as_str()
                .and_then(Self::unsealed)
                .or_else(|| {
                    end["rowId"]
                        .as_str()
                        .and_then(|id| self.index.get(id).copied())
                })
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
            r#""result":{{"page":[{}],"isDone":false,"continueCursor":"{}","pageStatus":null,"splitCursor":null}},"resultRows":[],"resultHash":"{function}:{}""#,
            items.join(","),
            Self::cursor(end, rows.last().copied()),
            rows.len()
        )
    }

    /// The deployment's cursor at the note `end`, sealed beside its stand
    /// (docs/spec/sync/pages.yaml, Stand), the last note the page returned.
    fn cursor(end: usize, stand: Option<usize>) -> String {
        stand.map_or_else(
            || format!(r#"{{\"e\":\"s{end}\"}}"#),
            |stand| {
                format!(
                    r#"{{\"k\":[[{stand}],[\"{}\"]],\"e\":\"s{end}\"}}"#,
                    Self::id(stand)
                )
            },
        )
    }

    fn unsealed(token: &str) -> Option<usize> {
        token.strip_prefix('s')?.parse().ok()
    }

    /// The note `at`'s fields as a page discloses them: `ready` whole, with its capability.
    fn disclosed(at: usize, ready: &str) -> String {
        let value = if ready == "body" {
            r#"{"text":"","marks":[]}"#
        } else {
            r#""""#
        };
        format!(
            r#""fields":{{"_creationTime":{at},"run":"{RUN}","{ready}":{value}}},"caps":[{{"field":"{ready}","cap":"00112233445566778899aabbccddeeff","upTo":0}}]"#
        )
    }

    /// The page of `notes:text` over the note `at`: the note whole, its plain text ready and its
    /// rich text only a manifest, as a query that reads one field of it discloses it.
    fn note(at: usize) -> String {
        let id = Self::id(at);
        format!(
            r#"{{"members":[[{{"table":"notes","rowId":"{id}"}}]],"changes":[[{{"table":"notes","rowId":"{id}",{}}}]],"files":[],"result":[null],"resultRows":[{{"path":"/0","table":"notes","rowId":"{id}"}}],"resultHash":"notes:text:{at}"}}"#,
            Self::disclosed(at, "plain"),
        )
    }

    /// An open's or a re-run's page of `function`, every member whole.
    fn page(&self, function: &str, end: usize) -> String {
        let rows = self.rows(end);
        let members = rows
            .iter()
            .map(|at| format!(r#"{{"table":"notes","rowId":"{}"}}"#, Self::id(*at)))
            .collect::<Vec<_>>();
        let changes = rows
            .iter()
            .map(|at| {
                format!(
                    r#"{{"table":"notes","rowId":"{}",{}}}"#,
                    Self::id(*at),
                    if self.bare {
                        Self::disclosed(*at, "plain")
                    } else {
                        Self::disclosed(*at, "body")
                    }
                )
            })
            .collect::<Vec<_>>();
        format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],{}}}"#,
            members.join(","),
            changes.join(","),
            Self::result(function, &rows, end)
        )
    }

    /// The page the `rows` read or re-run `request` names, as it reads now: the note a query reads
    /// by id, else the rows up to the note its page ends at.
    fn spanned(&self, request: &serde_json::Value) -> Result<serde_json::Value, String> {
        let at = |name: &str| {
            request[name]
                .as_u64()
                .and_then(|at| usize::try_from(at).ok())
        };
        let page = match at("note") {
            Some(note) => Self::note(note),
            None => self.page(
                request["query"].as_str().unwrap_or(""),
                at("end").unwrap_or_else(|| self.first()),
            ),
        };
        serde_json::from_str(&page).map_err(|error| error.to_string())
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
                            self.opens += 1;
                            self.opened(request)
                        }
                        Some("rerun") => {
                            let mut span = request.clone();
                            if let Some(span) = span.as_object_mut() {
                                for name in ["kind", "replicaId", "runtime", "known"] {
                                    span.remove(name);
                                }
                            }
                            format!(
                                r#"{{"pages":[{}],"spans":[{span}]}}"#,
                                self.spanned(request)?
                            )
                        }
                        Some("rows") => super::driver::fetched(&self.spanned(request)?, request)?,
                        Some("identity") => super::driver::signed_out(),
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
                    Some("batch") => r#"{"answers":[],"room":8192,"trace":{"segments":[],"read":0,"written":0,"contexts":0}}"#.to_owned(),
                    _ => return Ok(None),
                };
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                )))
            }
            _ => Ok(None),
        }
    }

    fn opened(&self, open: &serde_json::Value) -> String {
        let function = open["functionName"].as_str().unwrap_or("");
        if let Some(at) = open["args"]["id"]
            .as_str()
            .and_then(|id| self.index.get(id).copied())
        {
            return format!(
                r#"{{"pages":[{}],"spans":[{{"at":0,"query":"{function}","note":{at}}}]}}"#,
                Self::note(at)
            );
        }
        let end = self.end(open);
        format!(
            r#"{{"pages":[{}],"spans":[{{"at":0,"query":"{function}","end":{end}}}]}}"#,
            self.page(function, end)
        )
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
    answers: BTreeMap<u32, Vec<Option<CoreAnswer>>>,
    faults: Vec<String>,
    connects: usize,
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
        let core = Core::open(
            db,
            "",
            super::driver::SIGNED_OUT,
            entropy(),
            crate::KEY,
            now(1),
            std::sync::Arc::new(kernel::Inline),
        )
        .map_err(|error| error.to_string())?;
        let mut device = Self {
            core,
            step: 1,
            call: 0,
            published: BTreeMap::new(),
            shown: BTreeMap::new(),
            answers: BTreeMap::new(),
            faults: Vec::new(),
            connects: 0,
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
        let options = crate::scale::device::remote_options(root)?;
        inputs.extend([
            CoreInput::Jobs { local: true },
            CoreInput::Start {
                call: start,
                options,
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
                        self.connects += 1;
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
                        self.answers.entry(watch).or_default().push(answer.clone());
                        self.published.insert(watch, answer);
                    }
                    CoreEffect::Trace { span, failure } => {
                        self.faults.push(format!("{span}: {}", failure.message));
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
    let mut device = Device::open(&db, &placed.root, &mut deployment, online)?;
    device.watch(1, "notes:list", &mut deployment)?;
    let offline = device.shown.get(&1).map_or_default(Vec::len);
    if !online {
        if device.connects > 0 {
            return Err(format!(
                "reopened offline, the device connected {} times before the network rose",
                device.connects
            ));
        }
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
    Ok((listed, work, shown, if online { 0 } else { offline }))
}

type Reopened = (
    Result<usize, String>,
    u64,
    Vec<Result<usize, String>>,
    usize,
);

type Shown = [Result<usize, String>];

type Answered<'a> = (&'a Shown, usize);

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

/// The list's answers over notes no page carried the rich text of: each
/// connected, then the last reopened offline.
fn bare(
    pack: &str,
    dir: &Path,
    n: usize,
) -> Result<(Vec<Option<CoreAnswer>>, Option<CoreAnswer>), String> {
    let path = dir.join(format!("bare-{n}"));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let mut deployment = Deployment::new(n, false);
    deployment.bare = true;
    let online = {
        let mut device = Device::open(&db, &placed.root, &mut deployment, true)?;
        device.watch(1, "notes:list", &mut deployment)?;
        device
            .core
            .close(now(device.step + 1))
            .map_err(|error| error.to_string())?;
        device.answers.remove(&1).unwrap_or_default()
    };
    let mut device = Device::open(&db, &placed.root, &mut deployment, false)?;
    device.watch(1, "notes:list", &mut deployment)?;
    Ok((online, device.published.remove(&1).flatten()))
}

/// Whether the list over notes holding no state of a required field answered no untyped refusal,
/// and offline `EMBEDDED_UNHELD`.
fn unheld(pack: &str, dir: &Path, n: u64) -> Result<bool, String> {
    const UNHELD: &str = "EMBEDDED_UNHELD";
    let code = |answer: &CoreAnswer| match answer {
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => Some(
            failure
                .code
                .clone()
                .unwrap_or_else(|| format!("untyped {}", failure.message)),
        ),
        _ => None,
    };
    let mut counts = [0_u64; 2];
    let mut named = Vec::new();
    for (at, size) in [n, 10 * n].into_iter().enumerate() {
        let (online, offline) = bare(pack, dir, usize::try_from(size).unwrap_or(usize::MAX))?;
        let thrown = online.iter().flatten().filter_map(code).count();
        let last = offline.as_ref().and_then(code);
        counts[at] =
            u64::try_from(thrown).unwrap_or(u64::MAX) + u64::from(last.as_deref() != Some(UNHELD));
        named.push(format!(
            "online {}, offline {}",
            online
                .iter()
                .map(|answer| answer.as_ref().map_or_else(
                    || "loading".to_owned(),
                    |answer| code(answer).unwrap_or_else(|| "answered".to_owned())
                ))
                .collect::<Vec<_>>()
                .join(" > "),
            last.unwrap_or_else(|| "no refusal".to_owned())
        ));
    }
    let pass = counts == [0, 0];
    println!(
        "{}",
        super::gate(
            "L5",
            "required field unheld",
            &format!("untyped or missing refusals ({})", named.join("; ")),
            (n, 10 * n),
            (counts[0], counts[1]),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

fn unstale(
    id: &str,
    name: &str,
    (n, (small, large)): (u64, (Answered<'_>, Answered<'_>)),
    stale: impl Fn(&Shown, &Shown) -> usize,
) -> bool {
    let counted = |(shown, offline): (&Shown, usize)| {
        let (offline, online) = shown.split_at(offline.min(shown.len()));
        u64::try_from(stale(offline, online)).unwrap_or(u64::MAX)
    };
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
            &format!("stale answers ({}; {})", named(small.0), named(large.0)),
            (n, 10 * n),
            (small_stale, large_stale),
            "= 0",
            pass
        )
    );
    pass
}

fn woken(n: u64, [small, large, small_offline, large_offline]: [Answered<'_>; 4]) -> bool {
    let woken = unstale(
        "L3",
        "woken page online",
        (n, (small, large)),
        |_, online: &Shown| {
            online
                .iter()
                .filter(|listed| listed.as_ref().is_ok_and(|count| *count > KEPT))
                .count()
        },
    );
    let reconnected = unstale(
        "L4",
        "woken page reconnected",
        (n, (small_offline, large_offline)),
        |offline: &Shown, online: &Shown| {
            let pending = |listed: &Result<usize, String>| {
                listed
                    .as_ref()
                    .is_err_and(|why| why.contains("EMBEDDED_UNHELD"))
            };
            let paged = offline.iter().any(Result::is_ok);
            offline
                .iter()
                .filter(|listed| listed.is_err() && !pending(listed))
                .count()
                + online
                    .iter()
                    .skip_while(|listed| {
                        !paged && listed.as_ref().is_err_and(|why| why == "loading")
                    })
                    .filter(|listed| listed.is_err())
                    .count()
                + usize::from(!matches!(online.last(), Some(Ok(KEPT))))
        },
    );
    woken && reconnected
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale deleted <pack> [dir]");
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
    let woken = woken(
        n,
        [&small, &large, &small_offline, &large_offline].map(|reopened| (&*reopened.2, reopened.3)),
    );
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
    let unheld = match unheld(pack, &dir, n) {
        Ok(unheld) => unheld,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if listed && linear && opened && woken && unheld {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
