//! `revised <pack> [dir]` (docs/spec/mutations/revisions.yaml, Replicas; docs/spec/sync/pages.yaml,
//! Applied): `n` rows held whole by a `watch:window` page, each with a `watch:saves` page that lists
//! its revisions, and a savepoint of each by `watch:save`, against a deployment played in process
//! that applies each save and answers its page again after the commit. Where the page withholds
//! the revision, every save resolves once every held page has answered after its commit and the
//! device then holds none of the revisions it wrote; where it returns the revision whole, every
//! save resolves and the device keeps each; either way the last save takes as many watch runs and
//! store entries at `10n` as at `n`. Where only the window is held and the deployment
//! answers no page after the saves, the last save's release steps onto as many entries at `10n`
//! as at `n`, the revisions still waiting for their release included. Where the deployment then
//! refuses a write of each saved row and applies the next (docs/spec/mutations/revisions.yaml,
//! Listed), the refused write and the applied one after it both resolve, the device keeps one
//! `rejected` revision a row, and each row's watch shows the deployment's list as it answered
//! after the applied write where its page withholds the revisions, and the rejected one beside the
//! savepoint where it returns them.

use bench_driver::scale::driver::TRACE;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, now, request};

const RUN: &str = "revised";
const REVISIONS: &str = "__e_revisions";
/// The body of a `watch:bump` the played deployment refuses.
const REFUSED: &str = "refused";

/// What the played deployment's `watch:saves` page does with a revision once its save committed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Withheld,
    Whole,
    /// No `watch:saves` page is held, and no page answers again after a commit.
    Silent,
}

struct Deployment {
    socket: u32,
    window: Option<(u64, serde_json::Value)>,
    bodies: BTreeMap<usize, String>,
    version: (u64, u64),
    seen: u64,
    n: usize,
    page: Page,
    saved: BTreeMap<usize, String>,
    saves: BTreeMap<usize, (u64, serde_json::Value)>,
}

impl Deployment {
    const fn new(n: usize, page: Page) -> Self {
        Self {
            socket: 0,
            window: None,
            bodies: BTreeMap::new(),
            version: (0, 0),
            seen: 0,
            n,
            page,
            saved: BTreeMap::new(),
            saves: BTreeMap::new(),
        }
    }

    fn id(at: usize) -> String {
        super::store::convex_id(at)
    }

    fn revision(at: usize) -> String {
        super::store::numbered_id(10_002, at)
    }

    /// docs/spec/mutations/revisions.yaml, Content
    fn rev_id(at: usize) -> String {
        let mut held = Object::new();
        held.insert("run", Value::String(RUN.to_owned()));
        held.insert("n", Value::Float64(count(at)));
        held.insert("body", Value::String(at.to_string()));
        let mut hashed = Object::new();
        hashed.insert("table", Value::String("watch".to_owned()));
        hashed.insert("row", Value::String(Self::id(at)));
        hashed.insert("deleted", Value::Boolean(false));
        hashed.insert("value", Value::Object(held));
        let mut address = value::Hasher::new(value::Domain::REVISION);
        address.fixed(&Value::Object(hashed).encode());
        value::Hex::encode(&address.finish()[..])
            .chars()
            .take(32)
            .collect()
    }

    fn window(&self) -> String {
        let (mut members, mut changes, mut spliced) = (Vec::new(), Vec::new(), Vec::new());
        for at in 0..self.n {
            let id = Self::id(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            let body = self
                .bodies
                .get(&at)
                .cloned()
                .unwrap_or_else(|| at.to_string());
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{body}"}}}}"#
            ));
            spliced.push(format!(
                r#"{{"path":"/{at}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w"}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; self.n].join(","),
            spliced.join(",")
        )
    }

    fn saves_page(&self, at: usize) -> String {
        let row = Self::id(at);
        let mut members = vec![format!(r#"{{"table":"watch","rowId":"{row}"}}"#)];
        let mut changes = vec![format!(r#""watch|{row}""#)];
        let (mut result, mut spliced) = (Vec::new(), Vec::new());
        if let Some(rev_id) = self.saved.get(&at) {
            let revision = Self::revision(at);
            let status = Self::status(self.bodies.contains_key(&at));
            members.push(format!(r#"{{"table":"{REVISIONS}","rowId":"{revision}"}}"#));
            if self.page == Page::Whole {
                changes.push(format!(
                    r#"{{"table":"{REVISIONS}","rowId":"{revision}","fields":{{"_creationTime":{at},"revId":"{rev_id}","mutationId":"m","table":"watch","rowId":"{row}","origin":"savepoint","status":"{status}","deleted":false,"createdAt":0}}}}"#
                ));
                result.push("null".to_owned());
                spliced.push(format!(
                    r#"{{"path":"/0","table":"{REVISIONS}","rowId":"{revision}"}}"#
                ));
            } else {
                changes.push(format!(r#""{REVISIONS}|{revision}""#));
                result.push(format!(r#"{{"revId":"{rev_id}","status":"{status}"}}"#));
            }
        }
        let withheld = if self.page == Page::Whole {
            ""
        } else {
            r#","withheld":true"#
        };
        format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}]{withheld},"resultHash":"s:{at}:{}:{}"}}"#,
            members.join(","),
            changes.join(","),
            result.join(","),
            spliced.join(","),
            result.len(),
            Self::status(self.bodies.contains_key(&at))
        )
    }

    const fn status(bumped: bool) -> &'static str {
        if bumped { "active" } else { "retained" }
    }

    fn row(request: &serde_json::Value) -> Option<usize> {
        let n = if request["functionName"] == "watch:saves" {
            &request["args"]["n"]
        } else {
            &request["row"]
        };
        n.as_f64().and_then(|n| format!("{n}").parse().ok())
    }

    fn page(&self, request: &serde_json::Value) -> String {
        Self::row(request).map_or_else(|| self.window(), |at| self.saves_page(at))
    }

    fn answered(&self, request: &serde_json::Value) -> Result<String, String> {
        if request["kind"] == "rows" {
            let page = serde_json::from_str(&self.page(request)).map_err(|e| e.to_string())?;
            return super::driver::fetched(&page, request);
        }
        let span = Self::row(request).map_or_else(
            || r#"{"at":0}"#.to_owned(),
            |at| format!(r#"{{"at":0,"row":{at}}}"#),
        );
        Ok(format!(
            r#"{{"pages":[{}],"spans":[{span}]}}"#,
            self.page(request)
        ))
    }

    fn transition(&mut self, set: u64, updates: &[String]) -> String {
        let (start, ts) = self.version;
        let seen = std::mem::replace(&mut self.seen, ts + 1);
        self.version = (set, ts + 1);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{start},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(seen),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        )
    }

    fn update(query: u64, value: &str) -> String {
        format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
    }

    fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.saves.retain(|_, (held, _)| *held != query);
                        self.window = self.window.take().filter(|(held, _)| *held != query);
                    }
                    if add["type"] != "Add" {
                        continue;
                    }
                    let request = &add["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("identity") => super::driver::signed_out(),
                        Some("open" | "rerun" | "rows") => {
                            match Self::row(request) {
                                Some(at) => {
                                    self.saves.insert(at, (query, request.clone()));
                                }
                                None => self.window = Some((query, request.clone())),
                            }
                            self.answered(request)?
                        }
                        _ => continue,
                    };
                    updates.push(Self::update(query, &value));
                }
                Ok(vec![self.transition(new, &updates)])
            }
            Some("Mutation") => self.applied(&frame),
            _ => Ok(Vec::new()),
        }
    }

    fn applied(&mut self, frame: &serde_json::Value) -> Result<Vec<String>, String> {
        let request = &frame["args"][0]["request"];
        let (mut moved, mut bumped) = (Vec::new(), false);
        let answers = request["records"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|record| {
                let counter = record["c"].as_i64().unwrap_or(-1);
                let at = record["a"]["n"]
                    .as_f64()
                    .and_then(|n| format!("{n}").parse::<usize>().ok());
                if record["n"] == "watch:bump" {
                    let body = record["a"]["body"].as_str().unwrap_or_default();
                    if body == REFUSED {
                        return format!(
                            r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#
                        );
                    }
                    if let Some(at) = at {
                        self.bodies.insert(at, body.to_owned());
                        moved.push(at);
                        bumped = true;
                    }
                    return format!(
                        r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                    );
                }
                let checkpoint = record["r"]
                    .as_array()
                    .and_then(|named| named.first());
                let revisions = match (at, checkpoint) {
                    (Some(at), Some(checkpoint)) => {
                        let rev_id = Self::rev_id(at);
                        let named = format!(
                            r#"{{"ordinal":{},"revId":"{rev_id}"}}"#,
                            checkpoint["ordinal"].as_u64().unwrap_or(0)
                        );
                        self.saved.insert(at, rev_id);
                        moved.push(at);
                        named
                    }
                    _ => String::new(),
                };
                format!(
                    r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[{revisions}]}}}}"#
                )
            })
            .collect::<Vec<_>>();
        let mut texts = vec![format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
            answers.join(","),
            super::driver::timestamp(self.version.1 + 1)
        )];
        let updates = moved
            .iter()
            .filter_map(|at| self.saves.get(at))
            .chain(self.window.iter().filter(|_| bumped))
            .map(|(query, request)| Ok(Self::update(*query, &self.answered(request)?)))
            .collect::<Result<Vec<_>, String>>()?;
        let set = self.version.0;
        self.version.1 += 1;
        if self.page != Page::Silent {
            texts.push(self.transition(set, &updates));
        }
        Ok(texts)
    }

    fn settle(&mut self, driven: &mut Driven) -> Result<(), String> {
        for _ in 0..1_000 {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        self.version = (0, 0);
                        self.seen = 0;
                        self.saves.clear();
                        self.window = None;
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { socket, message } if socket == self.socket => {
                        for text in self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
        Err("the played deployment never quieted".to_owned())
    }
}

fn args(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    object.insert("run", Value::String(RUN.to_owned()));
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

fn count(at: usize) -> f64 {
    f64::from(u32::try_from(at).unwrap_or(u32::MAX))
}

struct Saved {
    unsettled: u64,
    refusals: u64,
    after: u64,
    kept: u64,
    listed: u64,
    /// The entries the store stepped onto for the last save, its release included.
    last: u64,
    runs: u64,
}

enum Called {
    Save(usize),
    Refused,
    After,
}

fn watched(n: usize, page: Page) -> Vec<CoreInput<'static>> {
    let mut watches = vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "watch:window",
            &args(vec![
                ("lo", Value::Float64(0.0)),
                ("hi", Value::Float64(count(n))),
            ]),
        ),
        hosted: true,
    }];
    for at in (0..n).filter(|_| page != Page::Silent) {
        watches.push(CoreInput::Watch {
            watch: u32::try_from(at + 2).unwrap_or(u32::MAX),
            provider: 0,
            request: request(
                CallKind::Query,
                "watch:saves",
                &args(vec![("n", Value::Float64(count(at)))]),
            ),
            hosted: true,
        });
    }
    watches
}

fn tally(driven: &mut Driven, calls: Vec<(u32, Called)>) -> Result<(u64, u64, u64), String> {
    let (mut unsettled, mut refusals, mut after) = (0, 0, 0);
    for (call, called) in calls {
        match (driven.settled(call), called) {
            (Some(CoreAnswer::Returned { value }), Called::Save(at)) => {
                let returned = Value::decode(&value).map_err(|_| "watch:save returned no value")?;
                if returned != Value::String(Deployment::rev_id(at)) {
                    return Err(format!(
                        "watch:save {at} named another revision: {returned:?}"
                    ));
                }
            }
            (Some(CoreAnswer::Returned { .. }), Called::After | Called::Refused) => {}
            (Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }), _) => {
                return Err(format!("a write failed: {}", failure.message));
            }
            (_, Called::Save(_)) => unsettled += 1,
            (_, Called::Refused) => refusals += 1,
            (_, Called::After) => after += 1,
        }
    }
    Ok((unsettled, refusals, after))
}

fn held(pack: &str, path: &Path) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(failed)?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    store.migration().prepare(&schema).map_err(failed)?;
    Ok(u64::try_from(store.doc().count().read(REVISIONS).map_err(failed)?).unwrap_or(0))
}

fn saved(pack: &str, dir: &Path, n: usize, page: Page, refused: bool) -> Result<Saved, String> {
    let path = dir.join(format!("revised-{}-{}-{n}", page as u8, u8::from(refused)));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut deployment = Deployment::new(n, page);
    deployment.settle(&mut driven)?;
    driven.drive(watched(n, page))?;
    deployment.settle(&mut driven)?;
    let (mut calls, mut last) = (Vec::new(), (0, 0));
    let mut call = |driven: &mut Driven,
                    deployment: &mut Deployment,
                    name: &str,
                    fields: Vec<(&str, Value)>,
                    called: Called|
     -> Result<(u64, u64), String> {
        let (stepped, ran) = (driven.core.store_steps(), driven.core.watch_runs());
        let id = driven.next_call();
        calls.push((id, called));
        driven.drive(vec![CoreInput::Call {
            call: id,
            request: request(CallKind::Mutation, name, &args(fields)),
        }])?;
        deployment.settle(driven)?;
        Ok((
            driven.core.store_steps() - stepped,
            driven.core.watch_runs() - ran,
        ))
    };
    for at in 0..n {
        let row = || ("n", Value::Float64(count(at)));
        last = call(
            &mut driven,
            &mut deployment,
            "watch:save",
            vec![row()],
            Called::Save(at),
        )?;
        if refused {
            for (body, called) in [
                (REFUSED.to_owned(), Called::Refused),
                (format!("b{at}"), Called::After),
            ] {
                call(
                    &mut driven,
                    &mut deployment,
                    "watch:bump",
                    vec![row(), ("body", Value::String(body))],
                    called,
                )?;
            }
        }
    }
    let (unsettled, refusals, after) = tally(&mut driven, calls)?;
    let beside = usize::from(page == Page::Whole && refused);
    let mut listed = 0;
    for at in (0..n).filter(|_| page != Page::Silent) {
        let watch = u32::try_from(at + 2).unwrap_or(u32::MAX);
        let Some(Ok(Value::Array(shown))) = driven.shown(watch).map(Value::decode) else {
            listed += 1;
            continue;
        };
        let saved = Value::String(Deployment::rev_id(at));
        let status = Value::String(Deployment::status(refused).to_owned());
        let savepoints = shown
            .iter()
            .filter(|entry| {
                matches!(entry, Value::Object(fields)
                    if fields.get("revId") == Some(&saved) && fields.get("status") == Some(&status))
            })
            .count();
        if savepoints != 1 || shown.len() != 1 + beside {
            listed += 1;
        }
    }
    let step = driven.step + 1;
    driven
        .core
        .close(now(step))
        .map_err(|error| error.to_string())?;
    let kept = held(pack, &path)?;
    Ok(Saved {
        unsettled,
        refusals,
        after,
        kept,
        listed,
        last: last.0,
        runs: last.1,
    })
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale revised <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        std::path::PathBuf::from,
    );
    let n = 2;
    let mut sizes = Vec::new();
    for (page, refused) in [
        (Page::Withheld, false),
        (Page::Whole, false),
        (Page::Silent, false),
        (Page::Withheld, true),
        (Page::Whole, true),
    ] {
        match (
            saved(pack, &dir, n, page, refused),
            saved(pack, &dir, 10 * n, page, refused),
        ) {
            (Ok(small), Ok(large)) => sizes.push((small, large)),
            (Err(error), _) | (_, Err(error)) => {
                eprintln!("revised: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    let [withheld, whole, silent, refused, shown] = &sizes[..] else {
        return ExitCode::FAILURE;
    };
    let n = n as u64;
    let lost = |saved: &Saved, n: u64| n.saturating_sub(saved.kept);
    let mut pass = true;
    pass &= nones(
        "Replicas",
        n,
        &[
            (
                "withheld revision save settles",
                "saves never resolved once every held page answered after their commit",
                withheld,
                (|saved: &Saved, _| saved.unsettled) as Pick,
            ),
            (
                "withheld revision leaves",
                "revisions the device holds that no query returned",
                withheld,
                |saved: &Saved, _| saved.kept,
            ),
            (
                "returned revision save settles",
                "saves never resolved once every held page answered after their commit",
                whole,
                |saved: &Saved, _| saved.unsettled,
            ),
            (
                "returned revision stays",
                "revisions a held page returned that the device lost",
                whole,
                lost,
            ),
        ],
    );
    pass &= listed(refused, shown, n);
    pass &= costs([withheld, whole, silent], n);
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn listed(refused: &(Saved, Saved), shown: &(Saved, Saved), n: u64) -> bool {
    nones(
        "Listed",
        n,
        &[
            (
                "refused write resolves",
                "refused writes of a row a page lists the revisions of that never resolved",
                refused,
                (|saved: &Saved, _| saved.refusals) as Pick,
            ),
            (
                "write after a refusal resolves",
                "writes after a refused one of their row that never resolved",
                refused,
                |saved: &Saved, _| saved.after,
            ),
            (
                "rejected revision kept",
                "rows whose rejected revision the device does not hold alone",
                refused,
                |saved: &Saved, n| saved.kept.abs_diff(n),
            ),
            (
                "watch shows the deployment's list",
                "rows whose page withholds its revisions not showing the deployment's savepoint alone",
                refused,
                |saved: &Saved, _| saved.listed,
            ),
            (
                "refused write resolves, revisions returned",
                "refused writes of a row a page returns the revisions of that never resolved",
                shown,
                |saved: &Saved, _| saved.refusals,
            ),
            (
                "write after a refusal resolves, revisions returned",
                "writes after a refused one of their row that never resolved",
                shown,
                |saved: &Saved, _| saved.after,
            ),
            (
                "rejected revision kept, revisions returned",
                "rows not holding their savepoint and rejected revision",
                shown,
                |saved: &Saved, n| saved.kept.abs_diff(2 * n),
            ),
            (
                "watch shows the rejected revision, revisions returned",
                "rows whose page returns its revisions not showing the savepoint and one revision beside",
                shown,
                |saved: &Saved, _| saved.listed,
            ),
        ],
    )
}

type Pick = fn(&Saved, u64) -> u64;

fn nones(item: &str, n: u64, gates: &[(&str, &str, &(Saved, Saved), Pick)]) -> bool {
    let mut pass = true;
    for (name, unit, sized, pick) in gates {
        pass &= super::none(
            item,
            name,
            unit,
            n,
            pick(&sized.0, n),
            pick(&sized.1, 10 * n),
        );
    }
    pass
}

fn costs([withheld, whole, silent]: [&(Saved, Saved); 3], n: u64) -> bool {
    let mut pass = true;
    for (name, sized) in [
        ("withheld revision save", withheld),
        ("returned revision save", whole),
    ] {
        pass &= super::flat(
            "Replicas",
            name,
            "entries stepped for the last save while every row's page lists its revisions",
            n,
            sized.0.last,
            sized.1.last,
        );
        pass &= super::flat(
            "Replicas",
            name,
            "watch runs the last save took while every row's page lists its revisions",
            n,
            sized.0.runs,
            sized.1.runs,
        );
    }
    pass &= super::flat(
        "Replicas",
        "unanswered revision release",
        "entries stepped for the last save while no page answered after any",
        n,
        silent.0.last,
        silent.1.last,
    );
    pass
}
