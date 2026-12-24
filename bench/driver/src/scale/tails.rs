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
/// The rows `burst` refuses in one answer, then ten times as many.
const BURST: usize = 20;
/// The pages listing `crowded`'s row and the fields it holds, then ten times as many.
const CROWD: usize = 3;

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

/// Answers each tail read standing by `answer` of its fields, in one transition.
fn answer(
    deployment: &mut Deployment,
    answer: &dyn Fn(&serde_json::Value) -> serde_json::Value,
) -> Result<(), String> {
    let updates = answers(deployment, answer);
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

/// A page's second answer changes its first row and hands both rows `B` at a later `upTo`; the tail
/// the sibling stood on under `A` is then refused. Whether the store then holds `B` for the
/// sibling, and the tails asked of it under `B`, no page answered after the refusal.
fn sibling(dir: &Path) -> Result<(bool, usize), String> {
    let store = settled(dir, "sibling", 2)?;
    let mut deployment = held(Arc::clone(&store), 1, "A")?;
    let row = hosted(1);
    let query = watched(&deployment, 0)?;
    let again = page_titled(0, ("B", 2), "g", "z");
    deployment.hold_page(0, &again);
    let set = deployment.version.0;
    deployment.transition(set, &[(query, again)]);
    deployment.drain()?;
    answer(&mut deployment, &|follow| {
        if follow["rowId"] == row.as_str() && follow["cap"] == capped("A") {
            serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" })
        } else {
            unread(follow)
        }
    })?;
    let asked = tails(&deployment)
        .iter()
        .flat_map(|(_, follows)| follows)
        .filter(|follow| follow["rowId"] == row.as_str() && follow["cap"] == capped("B"))
        .count();
    let local = crate::fixture::minted(TABLE, 1);
    let held = store.fields().grant(TABLE, &local, FIELD).map_err(failed)?;
    Ok((held == Some((capped("B"), 2)), asked))
}

/// As [`sibling`], no read answered for the device: the sibling's tail under `A` refused, then the
/// page's standing read answered naming the sibling alone, as a server that read the page's prints
/// before the refusal marked the sibling's would, and every read the device asks after it answered
/// whole (docs/spec/sync/pages.yaml, Known, Rewritten). The page's reads after that answer, and
/// whether the store holds `B` for the sibling.
fn marked(dir: &Path) -> Result<(usize, bool), String> {
    let store = settled(dir, "marked", 2)?;
    let mut deployment = held(Arc::clone(&store), 1, "A")?;
    let row = hosted(1);
    let held_pages = store.remote().held().list().map_err(failed)?;
    let page_key = &held_pages.first().ok_or("no page is held")?.subscription;
    let print = store
        .remote()
        .held()
        .prints(page_key)
        .map_err(failed)?
        .iter()
        .find(|print| *print.id == *row)
        .ok_or("the page holds no print of its second row")?
        .print;
    let query = watched(&deployment, 0)?;
    let again = page_titled(0, ("B", 2), "g", "z");
    deployment.hold_page(0, &again);
    let set = deployment.version.0;
    deployment.transition(set, &[(query, again.clone())]);
    deployment.drain()?;
    deployment.withheld = true;
    let mut seen: std::collections::BTreeSet<u64> = deployment.reads.keys().copied().collect();
    answer(&mut deployment, &|follow| {
        if follow["rowId"] == row.as_str() && follow["cap"] == capped("A") {
            serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" })
        } else {
            unread(follow)
        }
    })?;
    let mut alone: serde_json::Value = serde_json::from_str(&again).map_err(failed)?;
    alone["changes"][0][1] = serde_json::json!({
        "table": TABLE, "rowId": row, "print": { "$bytes": super::driver::base64(&print) },
    });
    let set = deployment.version.0;
    deployment.transition(set, &[(query, alone.to_string())]);
    deployment.drain()?;
    let mut reads = 0;
    loop {
        let asked: Vec<u64> = deployment
            .reads
            .iter()
            .filter(|(query, request)| request["kind"] == "open" && seen.insert(**query))
            .map(|(query, _)| *query)
            .collect();
        if asked.is_empty() || reads > 4 {
            break;
        }
        reads += asked.len();
        let set = deployment.version.0;
        let updates: Vec<(u64, String)> = asked
            .into_iter()
            .map(|query| (query, again.clone()))
            .collect();
        deployment.transition(set, &updates);
        deployment.drain()?;
    }
    if let Some(exit) = deployment.exit {
        return Err(format!("the driver ended {exit}"));
    }
    let local = crate::fixture::minted(TABLE, 1);
    let kept = store.fields().grant(TABLE, &local, FIELD).map_err(failed)?;
    Ok((reads, kept == Some((capped("B"), 2))))
}

/// A half of a split answering `rows` and continuing at `next`, each alone where `known` names the print
/// `prints` holds of it and whole under `cap` otherwise: the answer and the rows sent whole
/// (docs/spec/sync/pages.yaml, Known).
fn half(
    rows: std::ops::Range<usize>,
    (prints, known): (&BTreeMap<String, [u8; 8]>, &BTreeSet<[u8; 8]>),
    (cap, next): (&str, &str),
) -> (String, u64) {
    let mut page: serde_json::Value =
        serde_json::from_str(&page_of(rows.clone(), 0, (cap, 1), "s", "x")).unwrap_or_default();
    let mut whole = 0;
    for (place, row) in rows.enumerate() {
        let id = hosted(row);
        match prints.get(&id).filter(|print| known.contains(*print)) {
            Some(print) => {
                page["changes"][0][place] = serde_json::json!({
                    "table": TABLE, "rowId": id, "print": { "$bytes": super::driver::base64(print) },
                });
            }
            None => whole += 1,
        }
    }
    page["result"]["isDone"] = false.into();
    page["result"]["continueCursor"] = next.into();
    (page.to_string(), whole)
}

/// A held page of two rows disclosing `items` under `A`, split at its first; its two halves
/// opened and answered, a row alone where a half's `known` names its print, then the page left
/// (docs/spec/sync/pages.yaml, Known, Rewritten, Lent; docs/spec/fields/feeds.yaml, Durable). The
/// rows the halves were sent whole, the follows of the first row's field standing under `A`, and
/// whether, that tail answered, the store holds `A` with nothing reported.
fn halved(dir: &Path) -> Result<(u64, usize, bool), String> {
    use super::halves::{cursor, ending, new_reads, subscription};
    let store = settled(dir, "halved", 2)?;
    let mut driver = super::driver::open(
        Arc::clone(&store),
        value::Entropy::new([3; 32]),
        Operations::default(),
    )?;
    let parent = subscription(0, None);
    let socket = super::driver::scoping(&mut driver, vec![Arc::clone(&parent)])?;
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket);
    deployment.withheld = true;
    deployment.drain()?;
    let mut seen = BTreeSet::new();
    let opened = new_reads(&deployment, &mut seen);
    let [(open, 0, _)] = opened.as_slice() else {
        return Err("the held page did not open alone".to_owned());
    };
    let splits = cursor("s", 0);
    let mut whole: serde_json::Value =
        serde_json::from_str(&page_of(0..2, 0, ("A", 1), "h", "x")).map_err(failed)?;
    whole["result"]["splitCursor"] = splits.clone().into();
    whole["result"]["continueCursor"] = cursor("e", 1).into();
    let set = deployment.version.0;
    deployment.transition(set, &[(*open, whole.to_string())]);
    deployment.drain()?;
    let lender = store
        .remote()
        .held()
        .list()
        .map_err(failed)?
        .into_iter()
        .next()
        .ok_or("the held page did not land")?
        .subscription;
    let prints: BTreeMap<String, [u8; 8]> = store
        .remote()
        .held()
        .prints(&lender)
        .map_err(failed)?
        .iter()
        .map(|print| (print.id.to_string(), print.print))
        .collect();
    deployment.input(remote::Input::Call {
        call: 3,
        command: remote::Command::Scope(remote::RemoteScope {
            hold: vec![
                subscription(1, Some(ending(("cursor", "s")))),
                subscription(2, Some(ending(("rowId", &hosted(1))))),
            ],
            leave: Vec::new(),
        }),
    });
    deployment.drain()?;
    let nexts = [splits, cursor("e", 1)];
    let mut sent_whole = 0;
    let mut updates = Vec::new();
    for (query, id, known) in new_reads(&deployment, &mut seen) {
        let Some(at) = id.checked_sub(1).and_then(|at| usize::try_from(at).ok()) else {
            continue;
        };
        let next = nexts.get(at).ok_or("a half past the second opened")?;
        let (answered, missed) = half(at..at + 1, (&prints, &known), ("A", next));
        sent_whole += missed;
        updates.push((query, answered));
    }
    if updates.len() != 2 {
        return Err(format!("{} halves opened", updates.len()));
    }
    let set = deployment.version.0;
    deployment.transition(set, &updates);
    deployment.drain()?;
    deployment.input(remote::Input::Call {
        call: 4,
        command: remote::Command::Scope(remote::RemoteScope {
            hold: Vec::new(),
            leave: vec![parent],
        }),
    });
    deployment.drain()?;
    let row = hosted(0);
    let follows = tails(&deployment)
        .iter()
        .flat_map(|(_, follows)| follows)
        .filter(|follow| follow["rowId"] == row.as_str() && follow["cap"] == capped("A"))
        .count();
    answer(&mut deployment, &unread)?;
    let local = crate::fixture::minted(TABLE, 0);
    let kept = store.fields().grant(TABLE, &local, FIELD).map_err(failed)?;
    let clean = deployment.exit.is_none()
        && deployment.causes.is_empty()
        && deployment.refused.is_empty()
        && kept == Some((capped("A"), 1));
    Ok((sent_whole, follows, clean))
}

/// When the deployment refuses the tail a reopened store asks under the capability it kept.
#[derive(Clone, Copy, Debug)]
enum RefusalAt {
    /// Before the reopened page's first answer.
    Before,
    /// After it.
    After,
}

/// Refuses every tail standing under `A`'s capability, the others answered empty.
fn foreign(deployment: &mut Deployment) -> Result<usize, String> {
    let standing = under(deployment, "A");
    answer(deployment, &|follow| {
        if follow["cap"] == capped("A") {
            serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" })
        } else {
            unread(follow)
        }
    })?;
    Ok(standing)
}

/// The fields the tails standing ask under `cap`.
pub(super) fn under(deployment: &Deployment, cap: &str) -> usize {
    tails(deployment)
        .iter()
        .flat_map(|(_, follows)| follows)
        .filter(|follow| follow["cap"] == capped(cap))
        .count()
}

/// The page's rows equal, `B` handed them and the store closed before `B` is used; the store
/// opened again, its page's first answer equal, and the tails under `A` refused `when`. The tails
/// refused, those then asked under `B`, and the rows the store holds `B` for.
fn restarted(dir: &Path, when: RefusalAt) -> Result<[usize; 3], String> {
    let store = settled(dir, &format!("restarted-{when:?}"), 2)?;
    let mut deployment = held(store, 1, "A")?;
    handed(&mut deployment, 0, ("B", 2))?;
    let (store, pages) = deployment.close();
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([5; 32]),
        1,
        Operations::default(),
    )?
    .holding(pages);
    deployment.withheld = true;
    deployment.drain()?;
    let mut refused = 0;
    if matches!(when, RefusalAt::Before) {
        refused = foreign(&mut deployment)?;
    }
    deployment.withheld = false;
    let query = watched(&deployment, 0)?;
    let set = deployment.version.0;
    let first = page_to(0, ("B", 2), "B");
    deployment.transition(set, &[(query, first)]);
    deployment.drain()?;
    if matches!(when, RefusalAt::After) {
        refused = foreign(&mut deployment)?;
    }
    let mut kept = 0;
    for row in 0..2 {
        let local = crate::fixture::minted(TABLE, row);
        let grant = store.fields().grant(TABLE, &local, FIELD).map_err(failed)?;
        kept += usize::from(grant == Some((capped("B"), 2)));
    }
    Ok([refused, under(&deployment, "B"), kept])
}

/// `n` rows' tails under `A` refused in one answer, their page having since handed them `B`, or,
/// `newer` not, nothing. The page reads and the store's operations that cost, and the rows then
/// holding `B`.
fn burst(dir: &Path, n: usize, newer: bool) -> Result<[u64; 3], String> {
    let store = settled(dir, &format!("burst-{n}-{newer}"), n)?;
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([3; 32]),
        1,
        Operations::default(),
    )?;
    deployment.hold_page(0, &page_of(0..n, 0, ("A", 1), "h", "x"));
    deployment.drain()?;
    if newer {
        let query = watched(&deployment, 0)?;
        let again = page_of(0..n, 0, ("B", 2), "h", "x");
        deployment.hold_page(0, &again);
        let set = deployment.version.0;
        deployment.transition(set, &[(query, again)]);
        deployment.drain()?;
    }
    let before = deployment.answered.len();
    let mut refused = Ok(0);
    let work = storage::operated(&mut || {
        refused = foreign(&mut deployment);
        Ok(())
    })
    .map_err(failed)?;
    if refused? != n {
        return Err(format!("not every one of {n} tails was refused"));
    }
    let mut kept = 0;
    for row in 0..n {
        let local = crate::fixture::minted(TABLE, row);
        let grant = store.fields().grant(TABLE, &local, FIELD).map_err(failed)?;
        kept += u64::from(grant == Some((capped("B"), 2)));
    }
    Ok([
        (deployment.answered.len() - before) as u64,
        work.values().flatten().sum(),
        kept,
    ])
}

/// A page's `n` rows, their `items` followed by nothing, each written by one record the store then
/// refuses whole: the store work of the driver's second turn after it, which has nothing to do.
fn unwritten(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = store(dir, &format!("unwritten-{n}"))?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page_of(0..n + 1, 0, ("A", 1), "h", "x"));
    deployment.drain()?;
    let ids: Vec<String> = std::mem::take(&mut deployment.rows);
    let small = relisted();
    let mut item = Object::new();
    item.insert("title", Value::Array(vec![Value::String("y".to_owned())]));
    let mut crowded = Object::new();
    let items = vec![Value::Object(item); value::Limits::RECORD_COMMANDS + 1];
    crowded.insert(FIELD, Value::Array(items));
    let crowded = Value::Object(crowded);
    let (last, rows) = ids.split_last().ok_or("the page changed no row")?;
    let mut written: Vec<(&str, &Value)> = rows.iter().map(|row| (row.as_str(), &small)).collect();
    written.push((last, &crowded));
    if rows.len() != n || edited(&store, "m1", &written).is_ok() {
        return Err(format!(
            "a record writing {} rows was not refused",
            rows.len()
        ));
    }
    woken(&mut deployment, 9)?;
    let mut turned = Ok(());
    let work = storage::operated(&mut || {
        turned = woken(&mut deployment, 10);
        Ok(())
    })
    .map_err(failed)?;
    turned?;
    Ok(work.values().flatten().sum())
}

/// The page `at` listing row `0` alone, each of its `fields` fields disclosed under `cap`.
fn page_crowded(at: usize, fields: usize, (cap, up_to): (&str, i64)) -> String {
    let row = hosted(0);
    let values: serde_json::Map<String, serde_json::Value> = named(fields)
        .map(|field| (field, serde_json::json!([{ "title": ["x"] }])))
        .collect();
    let caps: Vec<serde_json::Value> = named(fields)
        .map(|field| serde_json::json!({ "field": field, "tag": cap }))
        .collect();
    serde_json::json!({
        "changes": [[{ "table": TABLE, "rowId": row, "fields": values, "caps": caps }]],
        "files": [],
        "result": { "page": [null], "isDone": true, "continueCursor": format!("{cap}{at}") },
        "resultRows": [{ "path": "/page/0", "table": TABLE, "rowId": row }],
        "upTo": up_to,
    })
    .to_string()
}

/// One row of `n` fields listed by `n` pages, each handed `A` then `B` equal; the tail the pages
/// share refuses every field under `A` in one answer. The page reads that cost, the reads of the
/// pages listing the row, and the fields then holding `B`.
fn crowded(dir: &Path, n: usize) -> Result<[u64; 3], String> {
    let store = wide(dir, &format!("crowded-{n}"), 1, n)?;
    let mut deployment = carrying(
        Arc::clone(&store),
        value::Entropy::new([3; 32]),
        n,
        Operations::default(),
    )?;
    for at in 0..n {
        deployment.hold_page(at, &page_crowded(at, n, ("A", 1)));
    }
    deployment.drain()?;
    let mut again = Vec::with_capacity(n);
    for at in 0..n {
        let page = page_crowded(at, n, ("B", 2));
        deployment.hold_page(at, &page);
        again.push((watched(&deployment, at)?, page));
    }
    let set = deployment.version.0;
    deployment.transition(set, &again);
    deployment.drain()?;
    let before = deployment.answered.len();
    let mut refused = Ok(0);
    let work = storage::operated(&mut || {
        refused = foreign(&mut deployment);
        Ok(())
    })
    .map_err(failed)?;
    if refused? != n {
        return Err(format!(
            "the pages' one tail read did not name {n} fields refused"
        ));
    }
    let local = crate::fixture::minted(TABLE, 0);
    let mut kept = 0;
    for field in named(n) {
        let grant = store
            .fields()
            .grant(TABLE, &local, &field)
            .map_err(failed)?;
        kept += u64::from(grant == Some((capped("B"), 2)));
    }
    Ok([
        (deployment.answered.len() - before) as u64,
        work.get("Subscriptions").map_or(0, |[reads, ..]| *reads),
        kept,
    ])
}

/// A page whose second row's field a write of the device waits on, its log not landed.
fn waiting(dir: &Path, name: &str) -> Result<(Arc<EmbeddedStore>, Deployment), String> {
    let (store, entropy) = store(dir, name)?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page(0, "A", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .get(1)
        .cloned()
        .ok_or("the page changed no second row")?;
    patched(&store, &row, &relisted()).map_err(failed)?;
    woken(&mut deployment, 9)?;
    Ok((store, deployment))
}

/// What drops the print of `left`'s second row, and whether its page then lists the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Its tail refused; the page lists it no more.
    Refused,
    /// Its tail's walk ended under a write waiting on it; the page lists it no more.
    Walked,
    /// As `Walked`, the page listing it still.
    Relisted,
}

/// A page's answer changing its first row, its second equal, and an answer of the second's tail
/// come in one transition: the tail's refusal, or the end of its walk under a write waiting on it,
/// whose landing spends the capability and drops the print the page's answer queued behind it
/// still names (docs/spec/sync/pages.yaml, Rewritten; docs/spec/fields/log.yaml, Landed). The
/// page then answers again. The rows the page's membership holds after each answer, and whether it
/// holds the second row's print.
fn left(dir: &Path, how: Left) -> Result<([usize; 2], [bool; 2]), String> {
    let (store, mut deployment) = if how == Left::Refused {
        let store = settled(dir, "left", 2)?;
        (Arc::clone(&store), held(store, 1, "A")?)
    } else {
        waiting(dir, &format!("left-{how:?}"))?
    };
    let subscription = store
        .remote()
        .held()
        .list()
        .map_err(failed)?
        .first()
        .map(|page| page.subscription.clone())
        .ok_or("the store holds no page")?;
    let row = hosted(1);
    let mut updates: Vec<(u64, String)> = tails(&deployment)
        .into_iter()
        .map(|(query, follows)| {
            let tails: Vec<serde_json::Value> = follows
                .iter()
                .map(|follow| {
                    if follow["rowId"] != row.as_str() {
                        unread(follow)
                    } else if how == Left::Refused {
                        serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" })
                    } else {
                        let mut ended = unread(follow);
                        ended["more"] = true.into();
                        ended
                    }
                })
                .collect();
            (query, serde_json::json!({ "tails": tails }).to_string())
        })
        .collect();
    if updates.is_empty() {
        return Err("no tail of the second row was asked".to_owned());
    }
    let rows = if how == Left::Relisted { 0..2 } else { 0..1 };
    let mut held = [0; 2];
    let mut printed = [false; 2];
    for ((page, held), printed) in [
        page_titled(0, ("A", 1), "g", "z"),
        page_of(rows, 0, ("A", 1), "k", "z"),
    ]
    .into_iter()
    .zip(&mut held)
    .zip(&mut printed)
    {
        deployment.hold_page(0, &page);
        updates.push((watched(&deployment, 0)?, page));
        let set = deployment.version.0;
        deployment.transition(set, &std::mem::take(&mut updates));
        deployment.drain()?;
        *held = store
            .remote()
            .held()
            .members(&subscription)
            .map_err(failed)?
            .len();
        let prints = store
            .remote()
            .held()
            .prints(&subscription)
            .map_err(failed)?;
        *printed = prints
            .iter()
            .any(|print| *print.id == *row && !print.rewritten);
    }
    Ok((held, printed))
}

/// A page's row nothing follows is handed `A`, then `B` equal; a write of the device follows its
/// field, whose tail under the stored `A` is refused. The tails refused, and whether the store
/// then holds `B`.
fn unfollowed(dir: &Path) -> Result<(usize, bool), String> {
    let (store, entropy) = store(dir, "unfollowed")?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page(0, "A", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    handed(&mut deployment, 0, ("B", 2))?;
    patched(&store, &row, &relisted()).map_err(failed)?;
    woken(&mut deployment, 9)?;
    let refused = foreign(&mut deployment)?;
    let held = store.fields().grant(TABLE, &row, FIELD).map_err(failed)?;
    Ok((refused, held == Some((capped("B"), 2))))
}

/// A query left while a write of each of its two rows waits on the row's field, its page then
/// handed `B` equal and the second row's tail under `A` refused, the first's write keeping the
/// page watched. The tails refused, and whether the store then holds `B` for the second row
/// (docs/spec/sync/pages.yaml, Closed; docs/spec/fields/feeds.yaml, Durable).
fn lingering(dir: &Path) -> Result<(usize, bool), String> {
    let (store, mut deployment) = waiting(dir, "lingering")?;
    let [first, row] = deployment
        .rows
        .get(..2)
        .and_then(|rows| rows.to_vec().try_into().ok())
        .ok_or("the page changed no two rows")?;
    patched_as(&store, "m2", &first, &relisted()).map_err(failed)?;
    woken(&mut deployment, 30)?;
    deployment.input(remote::Input::Call {
        call: 31,
        command: remote::Command::Scope(remote::RemoteScope {
            hold: Vec::new(),
            leave: vec![entry(0)],
        }),
    });
    woken(&mut deployment, 32)?;
    handed(&mut deployment, 0, ("B", 2))?;
    let second = hosted(1);
    let older = |follow: &serde_json::Value| {
        follow["rowId"] == second.as_str() && follow["cap"] == capped("A")
    };
    let refused = tails(&deployment)
        .iter()
        .flat_map(|(_, follows)| follows)
        .filter(|follow| older(follow))
        .count();
    let updates = tails(&deployment)
        .into_iter()
        .map(|(query, follows)| {
            let tails: Vec<serde_json::Value> = follows
                .iter()
                .map(|follow| {
                    if older(follow) {
                        serde_json::json!({ "field": follow["field"], "refusal": "capabilityForeign" })
                    } else {
                        unread(follow)
                    }
                })
                .collect();
            (query, serde_json::json!({ "tails": tails }).to_string())
        })
        .collect::<Vec<_>>();
    let set = deployment.version.0;
    deployment.transition(set, &updates);
    deployment.drain()?;
    if deployment.watching.is_empty() {
        return Err("the page left did not stay watched for the first row's write".to_owned());
    }
    let held = store.fields().grant(TABLE, &row, FIELD).map_err(failed)?;
    Ok((refused, held == Some((capped("B"), 2))))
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

/// A query listing two rows swapped for another listing the same rows and back, `swaps` times: the
/// fields the store holds as read after each, a tail read naming both fields throughout
/// (docs/spec/sync/pages.yaml, Closed).
fn swapped(dir: &Path, swaps: usize) -> Result<Vec<usize>, String> {
    let store = settled(dir, &format!("swapped-{swaps}"), 2)?;
    let mut deployment = held(Arc::clone(&store), 1, "A")?;
    deployment.hold_page(1, &page_of(0..2, 1, ("A", 1), "h", "x"));
    let mut reads = vec![store.fields().reads()];
    let mut call = 20;
    for swap in 0..swaps {
        deployment.input(remote::Input::Call {
            call,
            command: remote::Command::Scope(remote::RemoteScope {
                hold: vec![entry((swap + 1) % 2)],
                leave: vec![entry(swap % 2)],
            }),
        });
        woken(&mut deployment, call + 1)?;
        call += 2;
        let set = deployment.version.0;
        deployment.transition(set, &[]);
        deployment.drain()?;
        reads.push(store.fields().reads());
    }
    Ok(reads)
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
    patched(&store, &row, &relisted()).map_err(failed)?;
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
        sent(&deployment, "push", "records"),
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
pub(super) fn opens(deployment: &Deployment, cap: &str) -> usize {
    deployment
        .requests
        .iter()
        .filter(|request| request["kind"] == "open" && request["fields"][0]["cap"] == capped(cap))
        .count()
}

/// A co-member's frame placing one row of its own into `row`'s `items`
/// (docs/spec/sync/peers.yaml, Placed): the field followed from the placement, with no write of
/// the device's own (docs/spec/fields/log.yaml, Followed), and the prints the render dropped
/// handed to the driver, as the kernel hands them (docs/spec/sync/pages.yaml, Rewritten); or that
/// frame `taken` back, a verdict naming its record rejected (docs/spec/fields/log.yaml, Spent).
pub(super) fn placed(deployment: &mut Deployment, row: &str, taken: bool) -> Result<(), String> {
    let logged = authored(&mut blank(), 2, &["m"])?.encode();
    let (rows, taken) = if taken {
        (Vec::new(), vec![logged])
    } else {
        (vec![logged], Vec::new())
    };
    let shown = storage::room::Shown::Logged { rows, taken };
    roomed(deployment, row, vec![(FIELD.to_owned(), shown)])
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

/// What the answer handing `B` does with the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Stored,
    Skipped,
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
/// field opens under it; a page hands `B` and `B`'s empty final tail answers while that open is on
/// the wire; then the deployment answers the open `late`. The opens under `A`, those under `B` the
/// answer sent, no tail answered after it, and whether the store still holds `B`. `Stored`, the
/// store dropped the row's print before `B`, whose answer then stages the row; `Skipped`, the
/// answer is equal and nothing of it is stored.
fn reversed(dir: &Path, late: Late, by: By) -> Result<(usize, usize, bool), String> {
    let name = match late {
        Late::Refused => "reversed",
        Late::Covered => "covered",
        Late::Empty => "empty",
    };
    let (store, entropy) = store(dir, &format!("{name}-{by:?}"))?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = carrying(Arc::clone(&store), entropy, 1, Operations::default())?;
    deployment.hold_page(0, &page(0, "first", "h"));
    deployment.drain()?;
    let row = deployment
        .rows
        .first()
        .cloned()
        .ok_or("the page changed no row")?;
    placed(&mut deployment, &row, false)?;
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
        Late::Refused if by == By::Stored => ("B", 1),
        Late::Refused | Late::Covered | Late::Empty => ("B", 2),
    };
    if by == By::Stored {
        let unprinted = store.fields().unprint(TABLE, &row).map_err(failed)?;
        deployment.driver.unprint(value::Time::ZERO, &unprinted);
    }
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

/// A room's cells of a row it shows as `row`, and of the row's `field` as the room holds nothing
/// of it.
fn beside(row: storage::room::Shown, field: &str) -> Vec<(String, storage::room::Shown)> {
    vec![
        (String::new(), row),
        (field.to_owned(), storage::room::Shown::Summed(0)),
    ]
}

/// `n` writes to a field nothing followed, each one item longer than the last, its row deleted by a
/// member and the delete taken back: the items the row then shows, and the renders of the field
/// that took (docs/spec/principles.yaml, Cost).
fn regrown(dir: &Path, n: usize) -> Result<[usize; 2], String> {
    let (store, _) = store(dir, &format!("regrown-{n}"))?;
    prepare(&store, &super::counter::schema()).map_err(failed)?;
    let mut deployment = held(Arc::clone(&store), 1, "A")?;
    let row = deployment.rows.first().cloned();
    let row = row.ok_or("the page changed no row")?;
    for at in 1..=n {
        let mut written = relisted();
        if let Value::Object(fields) = &mut written
            && let Some(Value::Array(items)) = fields.get_mut(FIELD)
        {
            *items = vec![items[0].clone(); at];
        }
        patched_as(&store, &format!("m{at}"), &row, &written).map_err(failed)?;
    }
    roomed(
        &mut deployment,
        &row,
        beside(storage::room::Shown::Deleted, FIELD),
    )?;
    let before = store.fields().rendered();
    roomed(
        &mut deployment,
        &row,
        beside(storage::room::Shown::Landed, FIELD),
    )?;
    let renders = store.fields().rendered() - before;
    let image = store.doc().image(TABLE, &row).map_err(failed)?;
    let items = match image.as_ref().and_then(|image| image.get(FIELD)) {
        Some(Value::Array(items)) => items.len(),
        _ => 0,
    };
    Ok([items, usize::try_from(renders).unwrap_or(usize::MAX)])
}

/// The device's own write to a field of a row a member then deletes, the delete taken back: the
/// field as the row then shows it, the write `answered` or not while the row was hidden, and as it
/// showed before (docs/spec/sync/peers.yaml, Overlaid).
fn undeleted(
    dir: &Path,
    (field, followed): (&str, bool),
    answered: bool,
) -> Result<[Option<Value>; 2], String> {
    let name = format!("undeleted-{field}-{followed}-{answered}");
    let (mut deployment, row, written) = if field == FIELD {
        let store = if followed {
            settled(dir, &name, 1)?
        } else {
            let (store, _) = store(dir, &name)?;
            prepare(&store, &super::counter::schema()).map_err(failed)?;
            store
        };
        let mut deployment = held(store, 1, "A")?;
        let row = if followed {
            crate::fixture::minted(TABLE, 0)
        } else {
            let row = deployment.rows.first().cloned();
            deployment.drain()?;
            row.ok_or("the page changed no row")?
        };
        (deployment, row, relisted())
    } else {
        let (store, pages, row) = super::driver::tagged(dir, &name)?;
        let deployment = carrying(
            store,
            value::Entropy::new([5; 32]),
            1,
            Operations::default(),
        )?
        .holding(pages);
        let tags = Value::Array(vec![Value::String("m".to_owned())]);
        let written = std::iter::once((field.to_owned(), tags)).collect();
        (deployment, row, Value::Object(written))
    };
    deployment.drain()?;
    let store = Arc::clone(&deployment.store);
    let shows = || {
        let image = store.doc().image(TABLE, &row).map_err(failed)?;
        Ok::<_, String>(image.and_then(|image| image.get(field).cloned()))
    };
    patched(&store, &row, &written).map_err(failed)?;
    woken(&mut deployment, 9)?;
    let before = shows()?;
    let own = |row| beside(row, field);
    roomed(&mut deployment, &row, own(storage::room::Shown::Deleted))?;
    if answered {
        deployment.commit(if field == FIELD { MERGED } else { APPLIED });
        deployment.drain()?;
        roomed(&mut deployment, &row, own(storage::room::Shown::Deleted))?;
    }
    if shows()?.is_some() {
        return Err("the deleted row shows".to_owned());
    }
    if let Some(code) = deployment.exit {
        return Err(format!("{name}: the driver ended {code}"));
    }
    roomed(&mut deployment, &row, own(storage::room::Shown::Landed))?;
    Ok([before, shows()?])
}

/// A push's record merged into the fields it writes, its row yet to come.
const MERGED: &str = r#"{"outcome":"merge","readyThrough":1,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

/// A push's held record applied.
const APPLIED: &str = r#"{"outcome":"none","readyThrough":0,"rows":[],"held":[[{"verdict":"applied"}]],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

/// The device's own answered write to a field brought by its tail, spelled as the component spells
/// a row it stored, or `cut` short: the cursor the store then follows the field from, and the code
/// the driver ended with (docs/spec/storage/end.md, Failed).
fn brought(dir: &Path, cut: bool) -> Result<(Option<i64>, Option<&'static str>), String> {
    let store = settled(dir, &format!("brought-{cut}"), 1)?;
    let mut deployment = held(Arc::clone(&store), 1, "A")?;
    let row = crate::fixture::minted(TABLE, 0);
    patched(&store, &row, &relisted()).map_err(failed)?;
    woken(&mut deployment, 30)?;
    let pushed = deployment
        .requests
        .iter()
        .rev()
        .find(|request| request["kind"] == "push")
        .and_then(|request| request["records"][0]["w"][0][0]["row"]["$bytes"].as_str())
        .map(super::driver::unbase64)
        .ok_or("the driver sent no record")?;
    deployment.commit(MERGED);
    deployment.drain()?;
    let mut logged = sequence::fold::Row::decode(&pushed).map_err(|error| error.to_string())?;
    logged.stamp = 1;
    let mut spelled = sequence::fold::Bases::default().spell(&logged);
    if cut {
        spelled.pop();
    }
    answer(&mut deployment, &|follow| brings(follow, &spelled))?;
    let follows = store.fields().follows(&[(TABLE, &row)]).map_err(failed)?;
    let cursor = follows.first().and_then(|follow| follow.cursor);
    Ok((cursor.map(|cursor| cursor.ts), deployment.exit))
}

/// The answers a deployment gives [`stalled`]'s field, each bringing the same row.
const STALLS: usize = 4;

/// A field's tail bringing, answer after answer, a row made over another the log never brought: the
/// reads asked in place of one naming the same; then the row it lacked and the row again, the log
/// holding more: the cursor the field is read from next, and whether another read asks from it.
fn stalled(dir: &Path) -> Result<(usize, Option<i64>, bool), String> {
    let store = settled(dir, "stalled", 1)?;
    let mut deployment = held(Arc::clone(&store), 1, "A")?;
    let mut fold = blank();
    let under = authored(&mut fold, 3, &["u"])?;
    let over = authored(&mut fold, 2, &["u", "m"])?;
    let bases = sequence::fold::Bases::default();
    let [under, over] = [bases.spell(&under), bases.spell(&over)];
    let mut again = 0;
    for _ in 0..STALLS {
        let asked = tails(&deployment);
        if asked.len() != 1 {
            return Err(format!("{} tail reads of one page", asked.len()));
        }
        answer(&mut deployment, &|follow| brings(follow, &over))?;
        let next = tails(&deployment);
        again += usize::from(next[0].0 != asked[0].0 && next[0].1 == asked[0].1);
    }
    let asked = tails(&deployment);
    answer(&mut deployment, &|follow| {
        let mut tail = brings(follow, &under);
        if let Some(rows) = tail["rows"].as_array_mut() {
            rows.push(serde_json::json!({ "row": { "$bytes": super::driver::base64(&over) } }));
        }
        tail["prefix"] = 2.into();
        tail["more"] = true.into();
        tail
    })?;
    let row = crate::fixture::minted(TABLE, 0);
    let follows = store.fields().follows(&[(TABLE, &row)]).map_err(failed)?;
    let cursor = follows.first().and_then(|follow| follow.cursor);
    Ok((
        again,
        cursor.map(|cursor| cursor.ts),
        tails(&deployment) != asked,
    ))
}

type Verdict = (&'static str, String, bool);

fn refusals(dir: &Path) -> Result<Vec<Verdict>, String> {
    let [asked, reported, kept, standing, reasked] = refused(dir)?;
    let (stands, renewed) = sibling(dir)?;
    let before = restarted(dir, RefusalAt::Before)?;
    let after = restarted(dir, RefusalAt::After)?;
    let (bare, followed) = unfollowed(dir)?;
    let left_owing = lingering(dir)?;
    let (members, _) = left(dir, Left::Refused)?;
    let (spent, relisted) = (left(dir, Left::Walked)?, left(dir, Left::Relisted)?);
    let reports = failing(dir)?;
    let reads = swapped(dir, 3)?;
    let mut back = Vec::new();
    for field in [(FIELD, true), (FIELD, false), ("tags", true)] {
        for answered in [false, true] {
            back.push(undeleted(dir, field, answered)?);
        }
    }
    let grown = [regrown(dir, 10)?, regrown(dir, 100)?];
    let whole = brought(dir, false)?;
    let short = brought(dir, true)?;
    Ok(vec![
        (
            "the device's own row brought by its tail: the cursor followed from, the driver's end",
            format!("{whole:?}"),
            whole == (Some(1), None),
        ),
        (
            "a tail's row that does not decode: the cursor followed from, the driver's end",
            format!("{short:?}"),
            short.0.is_none() && short.1 == Some("EMBEDDED_REPLICATION"),
        ),
        (
            "a tail read's refused entries: refusals reported, capabilities kept, reads standing on them, reads under the capability handed next",
            format!(
                "{asked} refused: {reported} reported, {kept} kept, {standing} standing, {reasked} asked again"
            ),
            asked > 0 && reported == asked && kept == 0 && standing == 0 && reasked > 0,
        ),
        (
            "an equal row's tail refused after its page answered a changed sibling and handed both another capability: the other held, tails asked under it",
            format!("{stands}, {renewed} asked"),
            stands && renewed == 1,
        ),
        (
            "a store closed holding an older capability than its page handed, the older refused before the reopened page's equal first answer: tails refused, tails asked under the newer, rows holding it",
            format!("{before:?}"),
            before[0] > 0 && before[1] == before[0] && before[2] == before[0],
        ),
        (
            "a store closed holding an older capability than its page handed, the older refused after the reopened page's equal first answer: tails refused, tails asked under the newer, rows holding it",
            format!("{after:?}"),
            after[0] > 0 && after[1] == after[0] && after[2] == after[0],
        ),
        (
            "a row handed a newer capability while nothing followed its field, then followed and refused under the older: tails refused, the newer held",
            format!("{bare}, {followed}"),
            bare > 0 && followed,
        ),
        (
            "a query left while a write of each of its rows waits, its page then handed a newer capability equal and one row's older refused: tails refused, the newer held",
            format!("{left_owing:?}"),
            left_owing.0 > 0 && left_owing.1,
        ),
        (
            "a row refused in the transition that answers its page, then left out of the page's next answer: rows the page holds after each",
            format!("{members:?}"),
            members == [2, 1],
        ),
        (
            "a row whose tail ends its walk under a waiting write, landed ahead of its page's queued answer naming it equal, then left out of the page's next answer: rows the page holds after each, whether it holds the row's print",
            format!("{spent:?}"),
            spent == ([2, 1], [false, false]),
        ),
        (
            "the same row, listed still by the page's next answer: rows the page holds after each, whether it holds the row's print",
            format!("{relisted:?}"),
            relisted == ([2, 2], [false, true]),
        ),
        (
            "a query swapped for another listing the same rows, back and again: fields the store holds as read after each",
            format!("{reads:?}"),
            reads == [2; 4],
        ),
        (
            "a row a member deletes over the device's own write to a logged field, one nothing followed and a held one, each unanswered and answered, the delete taken back: the field before and after",
            format!("{back:?}"),
            back.iter()
                .all(|[before, after]| before.is_some() && before == after),
        ),
        (
            "10 and 100 writes growing a field nothing followed, its row deleted by a member and the delete taken back: items shown, renders of the field",
            format!("{grown:?}"),
            grown[0][0] == 10 && grown[1][0] == 100 && grown[0][1] == grown[1][1],
        ),
        (
            "a tail read the deployment failed: diagnostics reported",
            format!("{reports}"),
            reports > 0,
        ),
    ])
}

fn openings(dir: &Path) -> Result<Vec<Verdict>, String> {
    let (stood, opened, pushed) = raced(dir)?;
    let (first, reopened, _) = reversed(dir, Late::Refused, By::Stored)?;
    let (_, covered, held) = reversed(dir, Late::Covered, By::Stored)?;
    let (_, emptied, stayed) = reversed(dir, Late::Empty, By::Stored)?;
    let (_, _, reasked_refused) = reversed(dir, Late::Refused, By::Skipped)?;
    let (_, _, reasked_empty) = reversed(dir, Late::Empty, By::Skipped)?;
    Ok(vec![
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
            "an open refused, and one granting no field, after its page handed an equal row a newer capability: the newer held after each",
            format!("{reasked_refused}, {reasked_empty}"),
            reasked_refused && reasked_empty,
        ),
    ])
}

/// The merged forms of the races [`sibling`] and the `halves` group pass
/// (docs/spec/sync/pages.yaml, Known, Rewritten).
fn merged(dir: &Path) -> Result<Vec<Verdict>, String> {
    let (rereads, renewed_alone) = marked(dir)?;
    let (halved_whole, halved_follows, halved_clean) = halved(dir)?;
    Ok(vec![
        (
            "an equal row's tail refused under an older capability than its page handed, the page's standing read then answering it alone: page reads after that answer, the newer capability held",
            format!("{rereads} reads, {renewed_alone}"),
            rereads == 1 && renewed_alone,
        ),
        (
            "a held page's split whose first half takes a merged row alone, the page then left: rows sent whole, follows of the row's field under the stored capability, its tail answered with it still held",
            format!("{halved_whole} whole, {halved_follows} follows, {halved_clean}"),
            halved_whole == 0 && halved_follows == 1 && halved_clean,
        ),
    ])
}

fn batches(dir: &Path) -> Result<Vec<Verdict>, String> {
    let few = burst(dir, BURST, true)?;
    let many = burst(dir, 10 * BURST, true)?;
    let spent = burst(dir, BURST, false)?;
    let near = crowded(dir, CROWD)?;
    let far = crowded(dir, 10 * CROWD)?;
    let [judged, starts] = rotated(dir)?;
    let lacking = stalled(dir)?;
    let idle = [unwritten(dir, BURST)?, unwritten(dir, 10 * BURST)?];
    Ok(vec![
        (
            "n and 10n tails refused in one answer under older capabilities than their page handed: page reads, store operations, rows holding the newer",
            format!("{few:?} -> {many:?}"),
            few[0] > 0
                && many[0] == few[0]
                && many[1] <= 20 * few[1]
                && few[2] == BURST as u64
                && many[2] == 10 * BURST as u64,
        ),
        (
            "every field of a row of n and 10n fields as many pages list refused in one answer under older capabilities than the pages handed: page reads, reads of the pages listing it, fields holding the newer",
            format!("{near:?} -> {far:?}"),
            [(near, CROWD as u64), (far, 10 * CROWD as u64)]
                .iter()
                .all(|([reads, listing, kept], n)| *reads == 1 && *listing <= 2 * n && kept == n),
        ),
        (
            "tails refused under the capabilities their page last handed: page reads, store operations, rows holding another",
            format!("{spent:?}"),
            spent[0] == 0 && spent[2] == 0,
        ),
        (
            "n and 10n fields nothing followed, written by one record the store refused whole: store operations of the second turn after it",
            format!("{idle:?}"),
            idle[0] == idle[1],
        ),
        (
            "successive tail reads of a page over the same fields alike: pairs starting at the same field",
            format!("{starts} of {judged}"),
            judged >= 2 && starts == 0,
        ),
        (
            "a tail's row naming a row the field lacks, brought again to each read: reads asked again unchanged, then the row it lacked brought: the cursor followed from, whether it is read on from there",
            format!("{lacking:?}"),
            lacking == (0, Some(1), true),
        ),
    ])
}

fn gates(dir: &Path) -> Result<bool, String> {
    let verdicts = [refusals(dir)?, merged(dir)?, openings(dir)?, batches(dir)?].concat();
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
