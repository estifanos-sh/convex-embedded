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
//! - `sibling`: a page answers again, one row changed and its sibling equal, both handed `B` with
//!   no open on the wire; the sibling's tail standing on `A` is then refused. Gated: the store
//!   holds `B` for the sibling and its tail is asked under it, no page answered after.
//! - `marked`: as `sibling`, the page's standing read answered after the refusal naming the
//!   sibling alone. Gated: one read more, answered whole, and the store holds `B`.
//! - `halved`: a held page split at its first row, each half answering its row alone where its
//!   `known` names the row's print, the page then left. Gated: no row sent whole, the first row's
//!   field followed once under the stored capability, and its tail answered with it still held.
//! - `restarted`: a page hands an equal row `B` and the store closes before anything asks under it;
//!   the reopened page's first answer is equal and hands `B`, the tail under `A` refused before it
//!   or after it. Gated: the store ends holding `B` and the tail is asked under it.
//! - `unfollowed`: a page hands an equal row `B` while nothing follows its field, then a write of
//!   the device follows it under the stored `A`, which is refused. Gated: the store
//!   ends holding `B`.
//! - `lingering`: a query is left while a write of each of its two rows waits, its page then hands
//!   both `B` equal, and the second row's tail under `A` is refused. Gated: the store ends holding
//!   `B` for it.
//! - `burst`: `n` and `10n` equal rows handed `B`, every tail under `A` refused in one answer.
//!   Gated: the same page reads for both, each row holding `B`; refused under what the page last
//!   handed, none.
//! - `unwritten`: `n` and `10n` fields nothing followed, written by one record the store refuses
//!   whole. Gated: the second turn after it does the same store work for both.
//! - `crowded`: `n` and `10n` pages listing one row of as many fields, each page having handed
//!   `B`, every field refused under `A` in one answer. Gated: one page read for both, each field
//!   holding `B`, and the pages listing the row read at most twice each, to mark the row's print and
//!   to choose the page asked.
//! - `left`: one transition answers a page, one row changed and its sibling equal, and refuses the
//!   sibling's tail, or ends its walk while a write of the sibling waits on it; the page then
//!   answers without the sibling. Gated: the page holds it no more.
//! - `swapped`: a query swapped for another listing the same rows, back and again. Gated: the store
//!   holds both rows' fields as read after each swap, as the standing tail read names them.
//! - `undeleted`: a member's delete of a row the device wrote a field of, taken back. Gated: the
//!   row shows the write again.
//! - `failed`: a tail read the deployment fails whole. Gated: the driver reports it.
//! - `stalled`: tails bringing a row made over one the log never brought, then both. Gated: no read
//!   is asked again unchanged, and the standing read's next answer files both and reads on.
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

use std::path::Path;
use std::sync::Arc;

use remote::Operations;
use storage::{
    EmbeddedStore, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError,
};
use value::{Object, Value};

use super::driver::{Deployment, TRACE, carrying, prepare, store};

const TABLE: &str = "notes";
const FIELD: &str = "items";

#[expect(
    clippy::needless_pass_by_value,
    reason = "a `map_err` hands each error over by value"
)]
fn failed(error: impl ToString) -> String {
    error.to_string()
}

pub(super) fn hosted(row: usize) -> String {
    format!("r{row}")
}

/// The first `n` fields of a `notes` row, `items` the first.
fn named(n: usize) -> impl Iterator<Item = String> {
    std::iter::once(FIELD.to_owned()).chain((1..n).map(|at| format!("{FIELD}{at}")))
}

/// One pushed record inserting `rows` rows of `notes`, each of its first `fields` fields one item
/// whose `title` is a list, which the field log keeps.
fn inserted(store: &EmbeddedStore, rows: usize, fields: usize) -> Result<(), StorageError> {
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
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    for row in 0..rows {
        let mut written = Object::new();
        for field in named(fields) {
            let mut item = Object::new();
            item.insert("title", Value::Array(vec![Value::String("x".to_owned())]));
            written.insert(field.as_str(), Value::Array(vec![Value::Object(item)]));
        }
        store.run().write(
            &RunWrite::Insert {
                table: TABLE.to_owned(),
                id: crate::fixture::minted(TABLE, row),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
                audience: None,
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
pub(super) fn settled(dir: &Path, name: &str, rows: usize) -> Result<Arc<EmbeddedStore>, String> {
    wide(dir, name, rows, 1)
}

/// [`settled`], each row of `fields` fields.
fn wide(dir: &Path, name: &str, rows: usize, fields: usize) -> Result<Arc<EmbeddedStore>, String> {
    let (store, entropy) = store(dir, name)?;
    let mut schema = super::counter::schema();
    for table in &mut schema.tables {
        let table = Arc::make_mut(table);
        let merged = table.merge_fields.first().ok_or("notes merges no field")?;
        table.merge_fields = named(fields)
            .map(|field| storage::MergeFieldDef {
                field,
                ..merged.clone()
            })
            .collect();
    }
    prepare(&store, &schema).map_err(failed)?;
    inserted(&store, rows, fields).map_err(failed)?;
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
pub(super) fn page(at: usize, cap: &str, hash: &str) -> String {
    page_to(at, (cap, 1), hash)
}

/// The capability a device holds of a page's `tag` over the field value [`page_to`] hands
/// (docs/spec/fields/disclosure.yaml, Capability).
pub(super) fn capped(tag: &str) -> String {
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
fn page_to(at: usize, cap: (&str, i64), hash: &str) -> String {
    page_titled(at, cap, hash, "x")
}

/// [`page_to`], its first row's title `first`.
fn page_titled(at: usize, (cap, up_to): (&str, i64), hash: &str, first: &str) -> String {
    page_of(2 * at..2 * at + 2, at, (cap, up_to), hash, first)
}

/// The page `at` returning `rows`, its first row's title `first`.
pub(super) fn page_of(
    rows: std::ops::Range<usize>,
    at: usize,
    (cap, up_to): (&str, i64),
    hash: &str,
    first: &str,
) -> String {
    let changes = rows
        .clone()
        .zip(std::iter::once(first).chain(std::iter::repeat("x")))
        .map(|(row, title)| {
            format!(
                r#"{{"table":"{TABLE}","rowId":"{}","fields":{{"{FIELD}":[{{"title":["{title}"]}}]}},"caps":[{{"field":"{FIELD}","tag":"{cap}"}}]}}"#,
                hosted(row)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let nulls = vec!["null"; rows.len()].join(",");
    let listed = rows
        .enumerate()
        .map(|(path, row)| {
            format!(
                r#"{{"path":"/page/{path}","table":"{TABLE}","rowId":"{}"}}"#,
                hosted(row)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"changes":[[{changes}]],"files":[],"result":{{"page":[{nulls}],"isDone":true,"continueCursor":"{hash}{at}"}},"resultRows":[{listed}],"upTo":{up_to}}}"#
    )
}

/// A driver over `store` holding `pages` pages under `cap`, their tail reads asked.
pub(super) fn held(
    store: Arc<EmbeddedStore>,
    pages: usize,
    cap: &str,
) -> Result<Deployment, String> {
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
pub(super) fn tails(deployment: &Deployment) -> Vec<(u64, Vec<serde_json::Value>)> {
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
pub(super) fn watched(deployment: &Deployment, at: usize) -> Result<u64, String> {
    let id = format!("pg{at}");
    deployment
        .watching
        .iter()
        .rev()
        .find(|(_, page)| *page == id)
        .map(|(query, _)| *query)
        .ok_or_else(|| format!("no read watches {id}"))
}

/// Each tail read standing answered by `answer` of its fields.
pub(super) fn answers(
    deployment: &Deployment,
    answer: &dyn Fn(&serde_json::Value) -> serde_json::Value,
) -> Vec<(u64, String)> {
    tails(deployment)
        .into_iter()
        .map(|(query, follows)| {
            let tails: Vec<serde_json::Value> = follows.iter().map(answer).collect();
            (query, serde_json::json!({ "tails": tails }).to_string())
        })
        .collect()
}

/// The fields the tails standing ask under `cap`.
pub(super) fn under(deployment: &Deployment, cap: &str) -> usize {
    tails(deployment)
        .iter()
        .flat_map(|(_, follows)| follows)
        .filter(|follow| follow["cap"] == capped(cap))
        .count()
}

/// The query [`held`] holds as its page `at`.
pub(super) fn entry(at: usize) -> Arc<remote::RemoteSubscription> {
    let n = Value::Float64(if at == 0 { 0.0 } else { 1.0 });
    Arc::new(remote::RemoteSubscription {
        pull_fn: "notes:list".into(),
        pull_args: Value::Object(std::iter::once(("n".to_owned(), n)).collect()),
        result_cache_key: format!("notes:list:{at}").into(),
        cursor: None,
        end: None,
    })
}

/// A tail of `follow` that reads nothing and ends at the `upTo` it named.
pub(super) fn unread(follow: &serde_json::Value) -> serde_json::Value {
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
pub(super) fn woken(deployment: &mut Deployment, call: u64) -> Result<(), String> {
    deployment.input(remote::Input::Call {
        call,
        command: remote::Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()
}

/// The opens the driver sent under `cap`.
pub(super) fn opens(deployment: &Deployment, cap: &str) -> usize {
    deployment
        .requests
        .iter()
        .filter(|request| request["kind"] == "open" && request["fields"][0]["cap"] == capped(cap))
        .count()
}

/// An empty fold of the field [`FIELD`].
fn blank() -> sequence::fold::Fold {
    let kind = sequence::Kind::List(Box::new(sequence::Kind::Map(vec![(
        "title".to_owned(),
        sequence::Kind::List(Box::new(sequence::Kind::Value)),
    )])));
    sequence::fold::Fold::new(kind, sequence::fold::Fold::TOP)
}

/// The first row of the writer `by`, made over `fold`: one item a title.
fn authored(
    fold: &mut sequence::fold::Fold,
    by: u8,
    titles: &[&str],
) -> Result<sequence::fold::Row, String> {
    let writer = sequence::Writer([by; sequence::WRITER]);
    let frontier = fold.frontier();
    let items = titles.iter().map(|title| {
        let mut item = Object::new();
        item.insert(
            "title",
            Value::Array(vec![Value::String((*title).to_owned())]),
        );
        Value::Object(item)
    });
    let ops = fold
        .write(
            None,
            (&writer, 1),
            (&writer, 1),
            &Value::Array(items.collect()),
        )
        .map_err(failed)?;
    Ok(sequence::fold::Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    })
}

/// A co-member's frame placing a row made over another writer's, which the device holds not yet:
/// that writer's row, as its tail spells it.
pub(super) fn placed_over(deployment: &mut Deployment, row: &str) -> Result<Vec<u8>, String> {
    let mut fold = blank();
    let under = authored(&mut fold, 3, &["u"])?;
    let over = authored(&mut fold, 2, &["u", "m"])?;
    let shown = storage::room::Shown::Logged {
        rows: vec![over.encode()],
        taken: Vec::new(),
    };
    roomed(deployment, row, vec![(FIELD.to_owned(), shown)])?;
    Ok(sequence::fold::Bases::default().spell(&under))
}

/// A tail's answer to `follow` bringing one row stamped 1, as [`placed_over`] spells it.
pub(super) fn brings(follow: &serde_json::Value, spelled: &[u8]) -> serde_json::Value {
    let mut tail = unread(follow);
    tail["rows"] = serde_json::json!([
        { "row": { "$bytes": super::driver::base64(spelled) } }
    ]);
    tail["prefix"] = 1.into();
    tail["cursor"] = serde_json::json!({ "ts": 1, "seq": 0 });
    tail
}

/// A room's render of `row` as `cells`, the prints it dropped handed to the driver.
fn roomed(
    deployment: &mut Deployment,
    row: &str,
    cells: Vec<(String, storage::room::Shown)>,
) -> Result<(), String> {
    let store = Arc::clone(&deployment.store);
    let render = storage::room::Render {
        whose: storage::room::Whose::Own,
        standing: true,
        table: TABLE.to_owned(),
        row: row.to_owned(),
        id: row.to_owned(),
        cells,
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

/// `items` patched to one other item.
pub(super) fn relisted() -> Value {
    let mut item = Object::new();
    item.insert("title", Value::Array(vec![Value::String("y".to_owned())]));
    let mut written = Object::new();
    written.insert(FIELD, Value::Array(vec![Value::Object(item)]));
    Value::Object(written)
}

/// One record the device runs, patching `row` with `written`.
pub(super) fn patched(
    store: &EmbeddedStore,
    row: &str,
    written: &Value,
) -> Result<(), StorageError> {
    patched_as(store, "m1", row, written)
}

/// As [`patched`], by the mutation `id`, which no other write queued beside it names.
pub(super) fn patched_as(
    store: &EmbeddedStore,
    id: &str,
    row: &str,
    written: &Value,
) -> Result<(), StorageError> {
    edited(store, id, &[(row, written)])
}

/// One record the device runs as the mutation `id`, each row patched with what it is paired with.
fn edited(store: &EmbeddedStore, id: &str, rows: &[(&str, &Value)]) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: id.to_owned(),
            function: "notes:edit".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    for (row, written) in rows {
        store.run().write(
            &RunWrite::Patch {
                table: TABLE.to_owned(),
                id: (*row).to_owned(),
                unset: Vec::new(),
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
                audience: None,
            },
            &written.encode(),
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
