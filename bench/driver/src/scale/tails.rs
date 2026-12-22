//! `tails [dir]`: a field's tail read answered by hand (docs/spec/fields/feeds.yaml, Tail,
//! `CapabilityRefused`, Unrevoked, Walked).
//!
//! The store inserts `notes` rows whose `items` the field log keeps and settles them under hosted
//! ids; a driver then holds pages returning those rows, each row disclosing `items` under the
//! page's capability, so each page's tail names its rows' fields.
//!
//! - `refused`: every entry of a page's tail refused under the capability it named. Gated: the
//!   driver reports each refusal `EMBEDDED_INVALID_ARGUMENT`, drops that capability, and no tail
//!   read stands on it; the page handing another capability reads the fields again under it.
//! - `failed`: a tail read the deployment fails whole. Gated: the driver reports it.
//! - `rotated`: two pages of two fields each; each round answers every tail `more` with its cursor
//!   moved, then both pages again in one transition. Gated: each tail read a page sends over the
//!   same fields starts one field further on than the last that page sent.
//! - `raced`: a row only a page disclosed, its field written on the device, is opened under the
//!   page's capability `A`; the store is granted `B` at the same `upTo`, then the open is refused.
//!   Gated: `B` stays held, the refusal is reported, and the field's waiting write is pushed once
//!   its tail answers under `B`.
//! - `reversed`: a row with no pending write whose field a co-member's frame placed; a page hands
//!   `A` and the field opens under it, a page hands `B` at the same `upTo` and `B`'s empty final
//!   tail answers while that open is out, then the open is refused. Gated: the refusal itself
//!   opens the field under `B`, no tail answered after it.
//! - `covered`, `empty`: as `reversed`, `B` handed at a later `upTo`, and the open answered
//!   applied late, granting the field under `A` alone or no field. Gated: the store still holds
//!   `B`, and the answer opens the field under it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use remote::Operations;
use storage::{
    EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError,
};
use value::{Object, Value};

use super::driver::{Deployment, TRACE, carrying, prepare, store};

const TABLE: &str = "notes";
const FIELD: &str = "items";
/// The rounds `rotated` answers both pages' tails in.
const ROUNDS: usize = 6;

#[expect(
    clippy::needless_pass_by_value,
    reason = "a `map_err` hands each error over by value"
)]
fn failed(error: impl ToString) -> String {
    error.to_string()
}

fn hosted(row: usize) -> String {
    format!("r{row}")
}

/// One pushed record inserting `rows` rows of `notes`, each `items` one item whose `title` is a
/// list, which the field log keeps.
fn inserted(store: &EmbeddedStore, rows: usize) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "m0".to_owned(),
            function: "notes:add".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    for row in 0..rows {
        let mut item = Object::new();
        item.insert("title", Value::Array(vec![Value::String("x".to_owned())]));
        let mut written = Object::new();
        written.insert(FIELD, Value::Array(vec![Value::Object(item)]));
        store.run().write(
            &RunWrite::Insert {
                table: TABLE.to_owned(),
                id: crate::fixture::minted(TABLE, row),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(written).encode(),
        )?;
    }
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

/// A store whose `rows` inserts landed under hosted ids.
fn settled(dir: &Path, name: &str, rows: usize) -> Result<Arc<EmbeddedStore>, String> {
    let (store, entropy) = store(dir, name)?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    inserted(&store, rows).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 0, Operations::default())?;
    deployment.drain()?;
    let request = *deployment
        .pushes
        .first()
        .ok_or("the driver pushed nothing")?;
    deployment.pushes.clear();
    let inserts = (0..rows)
        .map(|row| format!(r#""{}""#, hosted(row)))
        .collect::<Vec<_>>()
        .join(",");
    deployment.feed(&format!(
        r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{{"outcome":"none","readyThrough":0,"effects":{{"inserts":[[{inserts}]]}}}}],{TRACE}}}}}"#
    ));
    deployment.drain()?;
    Ok(store)
}

/// The page `at` reads: rows `2at` and `2at + 1`, each disclosing `items` under `cap`.
fn page(at: usize, cap: &str, hash: &str) -> String {
    page_to(at, (cap, 1), hash)
}

/// The capability a device holds of a page's `tag` over the field value [`page_to`] hands
/// (docs/spec/fields/disclosure.yaml, Capability).
fn capped(tag: &str) -> String {
    let handed = storage::json::value(r#"[{"title":["x"]}]"#).unwrap_or(Value::Null);
    let mut digest = value::Hasher::new(value::Domain::PLAIN);
    digest.value(&handed);
    let digest = digest.finish();
    format!(
        "{tag}{}",
        value::Hex::encode(digest.get(..16).unwrap_or_default())
    )
}

/// [`page`], its rows' capability tagged `cap` reading up to `up_to`.
fn page_to(at: usize, (cap, up_to): (&str, i64), hash: &str) -> String {
    let rows = [2 * at, 2 * at + 1];
    let changes = rows
        .iter()
        .map(|row| {
            format!(
                r#"{{"table":"{TABLE}","rowId":"{}","fields":{{"{FIELD}":[{{"title":["x"]}}]}},"caps":[{{"field":"{FIELD}","tag":"{cap}"}}]}}"#,
                hosted(*row)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let listed = rows
        .iter()
        .enumerate()
        .map(|(path, row)| {
            format!(
                r#"{{"path":"/page/{path}","table":"{TABLE}","rowId":"{}"}}"#,
                hosted(*row)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"changes":[[{changes}]],"files":[],"result":{{"page":[null,null],"isDone":true,"continueCursor":"c"}},"resultRows":[{listed}],"resultHash":"{hash}{at}","upTo":{up_to}}}"#
    )
}

/// A driver over `store` holding `pages` pages under `cap`, their tail reads asked.
fn held(store: Arc<EmbeddedStore>, pages: usize, cap: &str) -> Result<Deployment, String> {
    let mut deployment = carrying(
        store,
        value::Entropy::new([3; 32]),
        pages,
        Operations::default(),
    )?;
    for at in 0..pages {
        deployment.hold_page(at, &page(at, cap, "h"));
    }
    deployment.drain()?;
    Ok(deployment)
}

/// The tail reads standing, each by its query with the fields it names.
fn tails(deployment: &Deployment) -> Vec<(u64, Vec<serde_json::Value>)> {
    deployment
        .held
        .iter()
        .filter(|(_, request)| request["kind"] == "tail")
        .map(|(query, request)| {
            let follows = request["follows"].as_array().cloned().unwrap_or_default();
            (*query, follows)
        })
        .collect()
}

/// The page read of the page `at`.
fn watched(deployment: &Deployment, at: usize) -> Result<u64, String> {
    let id = format!("pg{at}");
    deployment
        .watching
        .iter()
        .rev()
        .find(|(_, page)| *page == id)
        .map(|(query, _)| *query)
        .ok_or_else(|| format!("no read watches {id}"))
}

/// Answers each tail read standing by `answer` of its fields, in one transition.
fn answer(
    deployment: &mut Deployment,
    answer: &dyn Fn(&serde_json::Value) -> serde_json::Value,
) -> Result<(), String> {
    let updates: Vec<(u64, String)> = tails(deployment)
        .into_iter()
        .map(|(query, follows)| {
            let tails: Vec<serde_json::Value> = follows.iter().map(answer).collect();
            (query, serde_json::json!({ "tails": tails }).to_string())
        })
        .collect();
    let set = deployment.version.0;
    deployment.transition(set, &updates);
    deployment.drain()
}

/// The tail entries refused, the refusals the driver reported, the capabilities it then still
/// held, the tail reads standing on the refused capability, and those naming the one the page
/// handed next.
fn refused(dir: &Path) -> Result<[usize; 5], String> {
    let store = settled(dir, "refused", 2)?;
    let mut deployment = held(Arc::clone(&store), 1, "paged")?;
    let asked: usize = tails(&deployment)
        .iter()
        .map(|(_, follows)| follows.len())
        .sum();
    answer(
        &mut deployment,
        &|follow| serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" }),
    )?;
    let reported = deployment
        .causes
        .iter()
        .filter(|cause| cause.code.as_deref() == Some("EMBEDDED_INVALID_ARGUMENT"))
        .count();
    let mut kept = 0;
    for row in 0..2 {
        let local = crate::fixture::minted(TABLE, row);
        kept += usize::from(
            store
                .fields()
                .grant(TABLE, &local, FIELD)
                .map_err(failed)?
                .is_some(),
        );
    }
    let naming = |deployment: &Deployment, cap: &str| {
        tails(deployment)
            .iter()
            .filter(|(_, follows)| follows.iter().any(|follow| follow["cap"] == capped(cap)))
            .count()
    };
    let standing = naming(&deployment, "paged");
    let query = watched(&deployment, 0)?;
    let handed = page(0, "handed", "g");
    deployment.hold_page(0, &handed);
    let set = deployment.version.0;
    deployment.transition(set, &[(query, handed)]);
    deployment.drain()?;
    Ok([
        asked,
        reported,
        kept,
        standing,
        naming(&deployment, "handed"),
    ])
}

/// The diagnostics the driver reported once the deployment failed its tail read whole.
fn failing(dir: &Path) -> Result<usize, String> {
    let store = settled(dir, "failed", 2)?;
    let mut deployment = held(store, 1, "paged")?;
    let queries: Vec<u64> = tails(&deployment).iter().map(|(query, _)| *query).collect();
    let before = deployment.causes.len();
    deployment.failed(&queries);
    deployment.drain()?;
    Ok(deployment.causes.len() - before)
}

/// Over `rounds` of both pages' tails answered `more` and both pages answered again together: the
/// pairs of successive tail reads of one page naming the same two fields alike, and of those the
/// pairs that started at the same field.
fn rotated(dir: &Path) -> Result<[usize; 2], String> {
    let store = settled(dir, "rotated", 4)?;
    let mut deployment = held(store, 2, "paged")?;
    let mut judged_reads = BTreeSet::new();
    let mut last: BTreeMap<usize, (BTreeSet<String>, BTreeSet<String>, String)> = BTreeMap::new();
    let (mut judged, mut kept) = (0, 0);
    for round in 0..ROUNDS {
        for (query, follows) in tails(&deployment) {
            if !judged_reads.insert(query) {
                continue;
            }
            let named = |follow: &serde_json::Value| follow["field"].as_str().map(str::to_owned);
            let Some(page) = follows
                .first()
                .and_then(|follow| follow["rowId"].as_str())
                .and_then(|row| row.strip_prefix('r'))
                .and_then(|row| row.parse::<usize>().ok())
                .map(|row| row / 2)
            else {
                continue;
            };
            let fields: BTreeSet<String> = follows.iter().filter_map(named).collect();
            let waiting: BTreeSet<String> = follows
                .iter()
                .filter(|follow| follow.get("bound").is_some())
                .filter_map(named)
                .collect();
            let leader = follows.first().and_then(named).unwrap_or_default();
            if let Some((before, waited, led)) = last.get(&page)
                && fields.len() > 1
                && *before == fields
                && *waited == waiting
            {
                judged += 1;
                kept += usize::from(*led == leader);
            }
            last.insert(page, (fields, waiting, leader));
        }
        let ts = 10 + round;
        answer(&mut deployment, &|follow| {
            serde_json::json!({
                "field": follow["field"],
                "rows": [],
                "prefix": 0,
                "cursor": { "ts": ts, "seq": 0 },
                "more": true,
                "named": [],
                "upTo": 1,
            })
        })?;
        let mut pages = Vec::with_capacity(2);
        for at in 0..2 {
            let again = page(at, "paged", &format!("r{round}"));
            deployment.hold_page(at, &again);
            pages.push((watched(&deployment, at)?, again));
        }
        let set = deployment.version.0;
        deployment.transition(set, &pages);
        deployment.drain()?;
    }
    Ok([judged, kept])
}

/// The requests the driver sent of `kind`, of those that `carry`.
fn sent(deployment: &Deployment, kind: &str, carry: &str) -> usize {
    deployment
        .requests
        .iter()
        .filter(|request| request["kind"] == kind && request.get(carry).is_some())
        .count()
}

/// A tail of `follow` that reads nothing and ends at the `upTo` it named.
fn unread(follow: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "field": follow["field"],
        "rows": [],
        "prefix": 0,
        "cursor": { "ts": 10, "seq": 0 },
        "more": false,
        "named": [],
        "upTo": follow["upTo"],
    })
}

/// The driver woken for a commit its store made beside it.
fn woken(deployment: &mut Deployment, call: u64) -> Result<(), String> {
    deployment.input(remote::Input::Call {
        call,
        command: remote::Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()
}

/// A field whose writes wait on a page's row is opened under the capability the page handed,
/// `A`; the store is granted `B` at the same `upTo`, as another open's answer grants it, before
/// the open is refused (a page's `B` waits aside while the row's write does, sync/pages.yaml,
/// Paired). Whether the store still holds `B`, the refusals the driver reported, and the device's
/// records pushed once the field's tail answers again under `B`.
fn raced(dir: &Path) -> Result<(bool, usize, usize), String> {
    let (store, entropy) = store(dir, "raced")?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page(0, "A", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    patched(&store, &row).map_err(failed)?;
    woken(&mut deployment, 9)?;
    answer(&mut deployment, &unread)?;
    if sent(&deployment, "open", "fields") != 1 {
        return Err("the field was not opened under A".to_owned());
    }
    let open = *deployment.pushes.last().ok_or("no open on the wire")?;
    let granted = (
        TABLE.to_owned(),
        row.clone(),
        FIELD.to_owned(),
        "B".to_owned(),
        1,
    );
    store.fields().grant_all(&[granted]).map_err(failed)?;
    woken(&mut deployment, 10)?;
    let before = deployment.causes.len();
    deployment.feed(&format!(
        r#"{{"type":"MutationResponse","requestId":{open},"success":false,"result":"refused","logLines":[],"errorData":{{"code":"EMBEDDED_INVALID_ARGUMENT","refusal":"capabilityForeign"}}}}"#
    ));
    deployment.drain()?;
    let reported = deployment.causes[before..]
        .iter()
        .filter(|cause| cause.code.as_deref() == Some("EMBEDDED_INVALID_ARGUMENT"))
        .count();
    let held = store.fields().grant(TABLE, &row, FIELD).map_err(failed)?;
    answer(&mut deployment, &unread)?;
    Ok((
        held == Some(("B".to_owned(), 1)),
        reported,
        sent(&deployment, "push", "record"),
    ))
}

/// The page `at` handed again under `cap`, as its read reruns.
fn handed(deployment: &mut Deployment, at: usize, cap: (&str, i64)) -> Result<(), String> {
    let query = watched(deployment, at)?;
    let again = page_to(at, cap, cap.0);
    deployment.hold_page(at, &again);
    let set = deployment.version.0;
    deployment.transition(set, &[(query, again)]);
    deployment.drain()
}

/// The opens the driver sent under `cap`.
fn opens(deployment: &Deployment, cap: &str) -> usize {
    deployment
        .requests
        .iter()
        .filter(|request| request["kind"] == "open" && request["fields"][0]["cap"] == capped(cap))
        .count()
}

/// A co-member's frame placing one row of its own into `row`'s `items`
/// (docs/spec/sync/peers.yaml, Placed): the field followed from the placement, with no write of
/// the device's own (docs/spec/fields/log.yaml, Followed), and the prints the render dropped
/// handed to the driver, as the kernel hands them (docs/spec/sync/pages.yaml, Rewritten).
fn placed(deployment: &mut Deployment, row: &str) -> Result<(), String> {
    let store = Arc::clone(&deployment.store);
    let kind = sequence::Kind::List(Box::new(sequence::Kind::Map(vec![(
        "title".to_owned(),
        sequence::Kind::List(Box::new(sequence::Kind::Value)),
    )])));
    let writer = sequence::Writer([2; sequence::WRITER]);
    let mut fold = sequence::fold::Fold::new(kind, sequence::fold::Fold::TOP);
    let frontier = fold.frontier();
    let mut item = Object::new();
    item.insert("title", Value::Array(vec![Value::String("m".to_owned())]));
    let ops = fold
        .write(
            None,
            (&writer, 1),
            (&writer, 1),
            &Value::Array(vec![Value::Object(item)]),
        )
        .map_err(failed)?;
    let logged = sequence::fold::Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    }
    .encode();
    let render = storage::room::Render {
        table: TABLE.to_owned(),
        row: row.to_owned(),
        id: row.to_owned(),
        cells: vec![(
            FIELD.to_owned(),
            storage::room::Shown::Logged {
                rows: vec![logged],
                taken: Vec::new(),
            },
        )],
    };
    let me = sequence::room::Author {
        account: 1,
        device: 1,
    };
    let scope = sequence::room::Scope::Audience {
        audience: "room".to_owned(),
    };
    let handle = store.rooms().seat(storage::room::Room::new(me, scope));
    let rendered = store
        .rooms()
        .event(|event| {
            event.order((handle, "room"), |order| {
                order.facts.render(std::slice::from_ref(&render))
            })
        })
        .map_err(failed)?;
    store.rooms().close(handle);
    let (_, rendered) = rendered.ok_or("the placement did not render")?;
    deployment
        .driver
        .unprint(value::Time::ZERO, &rendered.unprinted);
    Ok(())
}

/// How the deployment answers the open sent under `A` once `B` was handed.
#[derive(Clone, Copy)]
enum Late {
    /// Refused `capabilityForeign`, `B` handed at `A`'s `upTo`.
    Refused,
    /// Applied, granting the field under `A` alone, `B` handed at a later `upTo`.
    Covered,
    /// Applied, granting no field, `B` handed at a later `upTo`.
    Empty,
}

/// A row with no pending write whose field a co-member's frame placed: a page hands `A` and the
/// field opens under it; a page hands `B` and `B`'s empty final tail answers while that open is
/// on the wire; then the deployment answers the open `late`. The opens under `A`, those under
/// `B` the answer sent, no tail answered after it, and whether the store still holds `B`.
fn reversed(dir: &Path, late: Late) -> Result<(usize, usize, bool), String> {
    let name = match late {
        Late::Refused => "reversed",
        Late::Covered => "covered",
        Late::Empty => "empty",
    };
    let (store, entropy) = store(dir, name)?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page(0, "first", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    placed(&mut deployment, &row)?;
    woken(&mut deployment, 9)?;
    handed(&mut deployment, 0, ("A", 1))?;
    let field = tails(&deployment)
        .first()
        .and_then(|(_, follows)| follows.first().map(|follow| follow["field"].clone()))
        .ok_or("no tail named the field")?;
    answer(&mut deployment, &unread)?;
    let first = opens(&deployment, "A");
    let open = *deployment.pushes.last().ok_or("no open on the wire")?;
    let b = match late {
        Late::Refused => ("B", 1),
        Late::Covered | Late::Empty => ("B", 2),
    };
    handed(&mut deployment, 0, b)?;
    answer(&mut deployment, &unread)?;
    let before = opens(&deployment, "B");
    let answered = match late {
        Late::Refused => format!(
            r#"{{"type":"MutationResponse","requestId":{open},"success":false,"result":"refused","logLines":[],"errorData":{{"code":"EMBEDDED_INVALID_ARGUMENT","refusal":"capabilityForeign"}}}}"#
        ),
        Late::Covered => format!(
            r#"{{"type":"MutationResponse","requestId":{open},"success":true,"result":{{"fields":[{{"field":{field},"cap":"{}","upTo":1}}]}},"logLines":[]}}"#,
            capped("A")
        ),
        Late::Empty => format!(
            r#"{{"type":"MutationResponse","requestId":{open},"success":true,"result":{{"fields":[]}},"logLines":[]}}"#
        ),
    };
    deployment.feed(&answered);
    deployment.drain()?;
    let held = store.fields().grant(TABLE, &row, FIELD).map_err(failed)?;
    Ok((
        first,
        opens(&deployment, "B") - before,
        held == Some((capped(b.0), b.1)),
    ))
}

/// One record the device runs, patching `row`'s `items` to one other item.
fn patched(store: &EmbeddedStore, row: &str) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: "m1".to_owned(),
            function: "notes:edit".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: None,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let mut item = Object::new();
    item.insert("title", Value::Array(vec![Value::String("y".to_owned())]));
    let mut written = Object::new();
    written.insert(FIELD, Value::Array(vec![Value::Object(item)]));
    store.run().write(
        &RunWrite::Patch {
            table: TABLE.to_owned(),
            id: row.to_owned(),
            unset: Vec::new(),
            time: None,
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &Value::Object(written).encode(),
    )?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn gates(dir: &Path) -> Result<bool, String> {
    let [asked, reported, kept, standing, reasked] = refused(dir)?;
    let reports = failing(dir)?;
    let [judged, starts] = rotated(dir)?;
    let (stood, opened, pushed) = raced(dir)?;
    let (first, reopened, _) = reversed(dir, Late::Refused)?;
    let (_, covered, held) = reversed(dir, Late::Covered)?;
    let (_, emptied, stayed) = reversed(dir, Late::Empty)?;
    let verdicts = [
        (
            "a tail read's refused entries: refusals reported, capabilities kept, reads standing on them, reads under the capability handed next",
            format!(
                "{asked} refused: {reported} reported, {kept} kept, {standing} standing, {reasked} asked again"
            ),
            asked > 0 && reported == asked && kept == 0 && standing == 0 && reasked > 0,
        ),
        (
            "a tail read the deployment failed: diagnostics reported",
            format!("{reports}"),
            reports > 0,
        ),
        (
            "an open refused under the capability it sent after the store was granted another: the other held, refusals reported, the waiting write pushed",
            format!("{stood}, {opened} reported, {pushed} pushed"),
            stood && opened == 1 && pushed > 0,
        ),
        (
            "an open refused after a tail under the capability handed since answered: opens under the first, then under the other with no tail answered after",
            format!("{first} under the first, {reopened} under the other"),
            first == 1 && reopened == 1,
        ),
        (
            "a late success of an open covering only the capability it sent, after another was handed at a later bound and its tail answered: the other held, opens under it",
            format!("{held}, {covered} opened"),
            held && covered == 1,
        ),
        (
            "a late success of an open granting no field, after another was handed at a later bound and its tail answered: the other held, opens under it",
            format!("{stayed}, {emptied} opened"),
            stayed && emptied == 1,
        ),
        (
            "successive tail reads of a page over the same fields alike: pairs starting at the same field",
            format!("{starts} of {judged}"),
            judged >= 2 && starts == 0,
        ),
    ];
    let mut pass = true;
    for (name, counted, held) in verdicts {
        println!(
            "gate {}",
            serde_json::json!({ "gate": format!("tails: {name} (docs/spec/fields/feeds.yaml, Tail, CapabilityRefused, Unrevoked, Walked)"), "counted": counted, "pass": held })
        );
        pass &= held;
    }
    Ok(pass)
}

pub fn run(args: &[String]) -> ExitCode {
    let dir = args.first().map_or_else(
        || std::env::temp_dir().join("tails-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(&dir);
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("RED tails: {error}");
            ExitCode::FAILURE
        }
    }
}
