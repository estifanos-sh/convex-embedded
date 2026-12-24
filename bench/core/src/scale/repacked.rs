//! `repacked <pack> [dir]`: a second pack installed in an instance that serves the bench
//! application's, its schema the application's with one table's string field declared a number
//! (docs/spec/runtime/kernel.yaml, Installed; docs/spec/storage/end.md, Reopen). Each case counts,
//! at `n` and `10n`, the writes the store lacks once the second pack is installed again:
//!
//! - `refused`: a row the second schema refuses refuses its install, the first pack serves on, the
//!   row is deleted, `n` rows of a local table and `n` of a replicated one are written, and the
//!   second pack is installed again (docs/spec/storage/migration.md, Failure);
//! - `failing`: as `refused`, each file operation of the first of the two installs failing in turn;
//! - `during`: `n` scheduled jobs, each inserting a row, fall due as the second pack's install
//!   begins, so they run between its units while the first pack serves
//!   (docs/spec/storage/migration.md, Units);
//! - `cleared`: a store the first pack left `n` rows of each table in opens under the second, and
//!   its host resets it at each turn of that install in turn, or closes it there and resets it once
//!   it is open again, before that install is asked again
//!   (docs/spec/storage/migration.md, Abandoned). The field declared is the replicated table's, so
//!   no local table changes and no restore is owed (docs/spec/storage/outbox.md, Restored);
//! - `reset`: a store whose local rows a compaction moved to the kept file is reset, then upgraded
//!   by a pack that drops a local table and one that declares it again, which owes a restore
//!   (docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/storage/outbox.md, Kept, Restored);
//! - `returned`: a store holds `n` rows of a local table no compaction moved yet, a second pack
//!   drops the table and a third declares it again, which owes a restore
//!   (docs/spec/storage/outbox.md, Restored);
//! - `answered`: the entries a store of `50n` rows reads and writes from the second pack's arrival
//!   until the first 20 rows are answered (principles.Cost).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use pack::{Digest, Manifest, Section};
use value::Value;

use super::device::{Driven, now, place, request};
use super::{flat, none, scratch};

const N: u32 = 20;
/// The call number the host resets under.
const RESET: u32 = 10_000;
const STRING: &[u8] = br#""fieldType":{"type":"string"}"#;
const NUMBER: &[u8; STRING.len()] = br#""fieldType":{"type":"number"}"#;
/// Every string is one, so no row of the table needs a check.
const ANY: &[u8; STRING.len()] = br#""fieldType":{"type":"any"   }"#;
/// The call that asks for the rows an upgraded application shows first.
const FIRST: u32 = 50_000;

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale repacked <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(1), "repacked");
    match cases(pack, &dir) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("repacked: {error}");
            ExitCode::FAILURE
        }
    }
}

fn cases(pack: &str, dir: &Path) -> Result<bool, String> {
    let (small, large) = (refused(pack, dir, N)?, refused(pack, dir, 10 * N)?);
    let mut held = true;
    for (what, unit, small, large) in [
        ("installs refused again", "installs", small.0, large.0),
        ("rows lost", "rows", small.1, large.1),
    ] {
        held &= none(
            "P5",
            &format!(
                "a pack refused for a row, the row deleted and more written under the pack that serves on, then installed: {what}"
            ),
            unit,
            u64::from(N),
            small,
            large,
        );
    }
    let (small, large) = (failing(pack, dir, N)?, failing(pack, dir, 10 * N)?);
    if small.0 == 0 || large.0 == 0 {
        return Err("no failed file operation refused the second install".to_owned());
    }
    held &= none(
        "P5",
        "a pack whose install a file's failure refused, more written under the pack that serves on, then installed: rows lost",
        "rows",
        u64::from(N),
        small.1,
        large.1,
    );
    held &= none(
        "P5",
        "jobs due as a second pack's install begins, each inserting a row: rows lost or doubled",
        "rows",
        u64::from(N),
        during(pack, dir, N)?,
        during(pack, dir, 10 * N)?,
    );
    for (when, resets) in [
        (
            "reset between the units of a second pack's install",
            Resets::Amid,
        ),
        (
            "whose upgrade a close cut short, reset before it is installed again",
            Resets::Before,
        ),
    ] {
        let small = cleared(pack, dir, N, resets)?;
        let large = cleared(pack, dir, 10 * N, resets)?;
        for (what, small, large) in [
            ("resets refused", small.0, large.0),
            ("rows that stand", small.1, large.1),
        ] {
            held &= none(
                "P5",
                &format!("a store of an earlier pack's rows {when}: {what}"),
                "rows",
                u64::from(N),
                small,
                large,
            );
        }
    }
    let small = reset(pack, dir, N)?;
    let large = reset(pack, dir, 10 * N)?;
    for (what, small, large) in [
        ("rows of a local table", small.0, large.0),
        ("rows of a replicated table", small.1, large.1),
    ] {
        held &= none(
            "P1",
            &format!("a store reset after a compaction, then upgraded: {what} that return"),
            "rows",
            u64::from(N),
            small,
            large,
        );
    }
    held &= none(
        "P5",
        "a local table a second pack drops and a third declares again, its rows not compacted between: rows lost",
        "rows",
        u64::from(N),
        returned(pack, dir, N)?,
        returned(pack, dir, 10 * N)?,
    );
    held &= first(pack, dir)?;
    std::fs::remove_dir_all(dir).ok();
    Ok(held)
}

/// The gates of [`answered`].
fn first(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (table, name) in [(Placed::Synced, "synced"), (Placed::Local, "local")] {
        let small = answered(pack, dir, 50 * N, table)?;
        let large = answered(pack, dir, 500 * N, table)?;
        for (what, at) in [("read", 0), ("written", 1)] {
            held &= flat(
                "P7",
                &format!(
                    "a {name} table's rows, its schema loosened by a second pack: the store's entries {what} before the first 20 rows are answered"
                ),
                "entries",
                u64::from(50 * N),
                small[at],
                large[at],
            );
        }
    }
    Ok(held)
}

/// `pack` placed at `to`, its schema declaring the string field `field` of `table` a `kind`: the
/// root it installs.
fn retyped(
    pack: &str,
    to: &Path,
    (table, field, kind): (&str, &str, &[u8; STRING.len()]),
) -> Result<String, String> {
    let spelled = [format!("\"{field}\":{{").as_bytes(), STRING].concat();
    let edit = (spelled.len() - STRING.len(), kind.as_slice());
    respelled(pack, to, (table, &spelled, edit))
}

/// `pack` placed at `to`, the bytes `edit` names of the first `spelled` its schema holds from
/// `table` on written over: the root it installs.
fn respelled(
    pack: &str,
    to: &Path,
    (table, spelled, (into, written)): (&str, &[u8], (usize, &[u8])),
) -> Result<String, String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let placed = place(pack, to)?;
    let read = std::fs::read(&placed.root).map_err(|error| text(&error))?;
    let manifest = Manifest::decode(&read, &runtime::ENGINE).map_err(|error| text(&error))?;
    let find = |bytes: &[u8], from: usize, wanted: &[u8]| {
        (bytes.get(from..))
            .and_then(|rest| rest.windows(wanted.len()).position(|at| at == wanted))
            .map(|at| from + at)
            .ok_or_else(|| {
                format!(
                    "the pack's schema holds no {}",
                    text(&wanted.escape_ascii())
                )
            })
    };
    let app = manifest.section("app").ok_or("no app section")?;
    let mut bytes = std::fs::read(to.join(app.file())).map_err(|error| text(&error))?;
    let schema = find(&bytes, 0, &placed.store)?;
    let named = find(&bytes, schema, table.as_bytes())?;
    let at = find(&bytes, named, spelled)? + into;
    bytes[at..at + written.len()].copy_from_slice(written);
    // The schema's hash leads its item (docs/spec/runtime/calls.yaml, Schema).
    let hash = find(&bytes, schema, manifest.schema.hex().as_bytes())?;
    let schema = Digest::of(&[table.as_bytes(), written].concat());
    bytes[hash..hash + 64].copy_from_slice(schema.hex().as_bytes());
    let retyped = Section::new("app", Digest::of(&bytes), bytes.len() as u64)
        .ok_or("no section for the retyped schema")?;
    std::fs::write(to.join(retyped.file()), &bytes).map_err(|error| text(&error))?;
    let sections = (manifest.sections().iter())
        .map(|section| {
            if section.name() == "app" {
                retyped.clone()
            } else {
                section.clone()
            }
        })
        .collect();
    let manifest = Manifest::new(manifest.engine, manifest.graph, schema, sections)
        .map_err(|error| text(&error))?;
    std::fs::write(&placed.root, manifest.encode()).map_err(|error| text(&error))?;
    Ok(placed.root)
}

fn object(fields: &[(&str, Value)]) -> Value {
    Value::Object(
        (fields.iter())
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
    )
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn count(count: u32) -> Value {
    Value::Float64(f64::from(count))
}

/// The bench application served over a fresh store at `dir`, its scheduler not yet run.
fn serving(pack: &str, dir: &Path) -> Result<Driven, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, false, &|_| Ok(()))?;
    match driven.install(root, None, Vec::new())? {
        Some(failure) => Err(format!("install: {}", failure.message)),
        None => Ok(driven),
    }
}

/// The length of the list `name` answers.
fn listed(driven: &mut Driven, name: &str, args: &Value) -> Result<u64, String> {
    match driven.call(CallKind::Query, name, args)? {
        Some(Value::Array(rows)) => Ok(rows.len() as u64),
        _ => Err(format!("{name} answered no list")),
    }
}

/// `n` rows of a local table and `n` of a replicated one written.
fn written(driven: &mut Driven, n: u32) -> Result<(), String> {
    driven.call(
        CallKind::Mutation,
        "local/finds:addMany",
        &object(&[("title", text("after")), ("n", count(n))]),
    )?;
    driven.call(
        CallKind::Mutation,
        "ceilings:fill",
        &object(&[
            ("run", text("after")),
            ("rows", count(n)),
            ("bytes", count(8)),
            ("last", count(8)),
            ("dry", Value::Boolean(false)),
        ]),
    )?;
    Ok(())
}

/// The rows of [`written`] the store holds: the local table's, and the replicated one's.
fn standing(driven: &mut Driven, n: u32) -> Result<(u64, u64), String> {
    let local = listed(driven, "local/finds:times", &object(&[]))?;
    let replicated = listed(
        driven,
        "ceilings:rows",
        &object(&[("run", text("after")), ("count", count(n))]),
    )?;
    Ok((local, replicated))
}

/// The rows of [`written`]'s `n` and `n` the store lacks.
fn lacked(driven: &mut Driven, n: u32) -> Result<u64, String> {
    let (local, replicated) = standing(driven, n)?;
    Ok(u64::from(n).abs_diff(local) + u64::from(n).abs_diff(replicated))
}

/// Whether the second install is refused again, and the rows then lacked.
fn refused(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let at = dir.join(format!("refused-{n}"));
    let mut driven = serving(pack, &at)?;
    let next = retyped(pack, &at.join("next"), ("shapeLocal", "body", NUMBER))?;
    let odd = |rest: &[(&str, Value)]| {
        let run = [
            ("run", text("odd")),
            ("from", count(0)),
            ("count", count(1)),
        ];
        object(&[&run, rest].concat())
    };
    driven.call(
        CallKind::Mutation,
        "local/shapes:insert",
        &odd(&[("bytes", count(8))]),
    )?;
    match driven.install(next.clone(), None, Vec::new())? {
        Some(failure) if failure.message.contains("rejected shapeLocal row") => {}
        Some(failure) => return Err(format!("the second install: {}", failure.message)),
        None => return Err("the second schema took the row it refuses".to_owned()),
    }
    driven.call(CallKind::Mutation, "local/shapes:remove", &odd(&[]))?;
    written(&mut driven, n)?;
    let again = driven.install(next, None, Vec::new())?.is_some();
    Ok((u64::from(again), lacked(&mut driven, n)?))
}

/// The second pack's install run with each file operation of it failing in turn, until one meets
/// no failure: the installs refused with the first pack serving on, and the most rows one of them
/// lacked once the second pack was installed again.
fn failing(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let (mut refused, mut most) = (0, 0);
    for after in 0.. {
        let at = dir.join(format!("failing-{n}"));
        let mut driven = serving(pack, &at)?;
        let next = retyped(pack, &at.join("next"), ("shapeLocal", "body", NUMBER))?;
        storage::FILES.fail_once(after);
        let failure = driven.install(next.clone(), None, Vec::new());
        storage::FILES.fail_after(None);
        if failure?.is_none() {
            break;
        }
        written(&mut driven, n)?;
        if let Some(failure) = driven.install(next, None, Vec::new())? {
            return Err(format!("the install after a failure: {}", failure.message));
        }
        refused += 1;
        most = most.max(lacked(&mut driven, n)?);
    }
    Ok((refused, most))
}

/// How far the rows the jobs left are from one a job.
fn during(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let at = dir.join(format!("during-{n}"));
    let mut driven = serving(pack, &at)?;
    let next = retyped(pack, &at.join("next"), ("finds", "title", NUMBER))?;
    for job in 0..n {
        driven.call(
            CallKind::Mutation,
            "local/jobs:jobsInsert",
            &object(&[("run", text("job")), ("n", count(job))]),
        )?;
    }
    let jobs = vec![CoreInput::Jobs { local: true }];
    if let Some(failure) = driven.install(next, None, jobs)? {
        return Err(format!("the second install: {}", failure.message));
    }
    driven.drive(Vec::new())?;
    let mut left = 0;
    for job in 0..n {
        let row = driven.call(
            CallKind::Query,
            "local/shapes:point",
            &object(&[("run", text("job")), ("n", count(job))]),
        );
        // `unique` refuses a row a job left twice.
        left += u64::from(!matches!(row, Ok(Some(Value::Object(_)))));
    }
    Ok(left)
}

/// When the host resets the store: at a turn of the install, or before it, an earlier install of
/// the same pack closed at that turn.
#[derive(Clone, Copy)]
enum Resets {
    Amid,
    Before,
}

/// Over each turn of the install in turn: the resets refused, and the most rows that stood once a
/// reset was answered done and the second pack served.
fn cleared(pack: &str, dir: &Path, n: u32, resets: Resets) -> Result<(u64, u64), String> {
    let (mut unanswered, mut most) = (0, 0);
    for turns in 0.. {
        let at = dir.join(format!("cleared-{n}"));
        let mut driven = serving(pack, &at)?;
        let next = retyped(pack, &at.join("next"), ("ceilings", "body", NUMBER))?;
        written(&mut driven, n)?;
        let step = driven.step;
        (driven.core.close(now(step + 1))).map_err(|error| error.to_string())?;
        let mut driven = reopened(driven, &at, step + 2)?;
        let reset = CoreInput::Reset { call: RESET };
        match resets {
            Resets::Amid => driven.later = Some((turns, reset)),
            Resets::Before => {
                driven.later = Some((turns, CoreInput::Close { call: RESET + 1 }));
                let closed = driven.install(next.clone(), None, Vec::new())?;
                if closed.is_none() || driven.later.is_some() {
                    break;
                }
                let step = driven.step;
                driven = reopened(driven, &at, step + 1)?;
                driven.drive(vec![reset])?;
            }
        }
        if let Some(failure) = driven.install(next, None, Vec::new())? {
            return Err(format!("the second install: {}", failure.message));
        }
        if driven.later.is_some() {
            break;
        }
        let answer = driven.settled(RESET);
        if matches!(answer, Some(CoreAnswer::Done)) {
            most = most.max(2 * u64::from(n) - lacked(&mut driven, n)?);
        } else {
            unanswered += 1;
        }
    }
    Ok((unanswered, most))
}

/// The rows that stand once a store is reset and an upgrade that owes a restore carries it.
fn reset(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64), String> {
    let at = dir.join(format!("reset-{n}"));
    let mut driven = serving(pack, &at)?;
    let without = respelled(
        pack,
        &at.join("without"),
        ("shapeLocal", b"shapeLocal", (0, b"shapeOther")),
    )?;
    let next = retyped(pack, &at.join("next"), ("shapeLocal", "body", NUMBER))?;
    written(&mut driven, n)?;
    // Enough rows written and deleted that a compaction moves the rows' items to the kept file.
    let dropped = [
        ("run", text("dropped")),
        ("from", count(0)),
        ("count", count(1 << 12)),
    ];
    driven.call(
        CallKind::Mutation,
        "local/shapes:insert",
        &object(&[&dropped[..], &[("bytes", count(8))]].concat()),
    )?;
    driven.call(CallKind::Mutation, "local/shapes:remove", &object(&dropped))?;
    driven.drive(vec![CoreInput::Reset { call: RESET }])?;
    if !matches!(driven.settled(RESET), Some(CoreAnswer::Done)) {
        return Err("the reset was not answered done".to_owned());
    }
    if standing(&mut driven, n)? != (0, 0) {
        return Err("a reset left rows".to_owned());
    }
    for next in [without, next] {
        if let Some(failure) = driven.install(next, None, Vec::new())? {
            return Err(format!("the upgrade: {}", failure.message));
        }
    }
    standing(&mut driven, n)
}

/// The rows a local table lacks once a schema that drops it stood between two that declare it.
fn returned(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let at = dir.join(format!("returned-{n}"));
    let (mut driven, root) = Driven::prepared(pack, None, &at, false, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let without = respelled(
        pack,
        &at.join("next"),
        ("shapeLocal", b"shapeLocal", (0, b"shapeOther")),
    )?;
    let rows = [
        ("run", text("kept")),
        ("from", count(0)),
        ("count", count(n)),
        ("bytes", count(8)),
    ];
    driven.call(CallKind::Mutation, "local/shapes:insert", &object(&rows))?;
    for next in [without, root] {
        if let Some(failure) = driven.install(next, None, Vec::new())? {
            return Err(format!("the upgrade: {}", failure.message));
        }
    }
    let shows = object(&[("numItems", count(2 * n)), ("cursor", Value::Null)]);
    let page = driven.call(
        CallKind::Query,
        "local/shapes:page",
        &object(&[("run", text("kept")), ("paginationOpts", shows)]),
    )?;
    let held = (page.as_ref())
        .and_then(|page| page.get("page").and_then(Value::as_array))
        .ok_or("local/shapes:page answered no page")?;
    Ok(u64::from(n).abs_diff(held.len() as u64))
}

#[derive(Clone, Copy)]
enum Placed {
    Synced,
    Local,
}

/// The store's entries read and written from a second pack's arrival, which loosens the schema of
/// a table holding `n` landed rows, until its first 20 are answered.
fn answered(pack: &str, dir: &Path, n: u32, placed: Placed) -> Result<[u64; 2], String> {
    let at = dir.join(format!("answered-{n}"));
    let landed = |store: &storage::EmbeddedStore| match placed {
        Placed::Synced => paged(store, n),
        Placed::Local => Ok(()),
    };
    let (mut driven, root) = Driven::prepared(pack, None, &at, false, &landed)?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let run = ("run", text("after"));
    let (table, name, limits) = match placed {
        Placed::Synced => ("ceilings", "ceilings:rows", ("count", count(20))),
        Placed::Local => {
            for from in (0..n).step_by(1000) {
                driven.call(
                    CallKind::Mutation,
                    "local/shapes:insert",
                    &object(&[
                        run.clone(),
                        ("from", count(from)),
                        ("count", count(1000.min(n - from))),
                        ("bytes", count(200)),
                    ]),
                )?;
            }
            let first = object(&[("numItems", count(20)), ("cursor", Value::Null)]);
            ("shapeLocal", "local/shapes:page", ("paginationOpts", first))
        }
    };
    let next = retyped(pack, &at.join("next"), (table, "body", ANY))?;
    let asked = CoreInput::Call {
        call: FIRST,
        request: request(CallKind::Query, name, &object(&[run, limits])),
    };
    driven.settles = Some(Vec::new());
    driven.touched = Some(Vec::new());
    if let Some(failure) = driven.install(next, None, vec![asked])? {
        return Err(format!("the second install: {}", failure.message));
    }
    let shown = match driven.settled(FIRST) {
        Some(CoreAnswer::Returned { value }) => Value::decode(&value).ok(),
        _ => None,
    };
    let rows = match &shown {
        Some(Value::Array(rows)) => rows.len(),
        Some(page) => (page.get("page").and_then(Value::as_array)).map_or(0, <[Value]>::len),
        None => 0,
    };
    if rows != 20 {
        return Err(format!("{name} answered no 20 rows"));
    }
    let settled = (driven.settles.iter().flatten())
        .find(|settle| settle.call == FIRST)
        .ok_or("the first answer has no turn")?
        .step;
    let mut spent = [0, 0];
    for (_, [read, written]) in (driven.touched.iter().flatten()).filter(|(at, _)| *at <= settled) {
        spent[0] += read;
        spent[1] += written;
    }
    Ok(spent)
}

/// `n` rows of a replicated table, landed as pages of 100.
fn paged(store: &storage::EmbeddedStore, n: u32) -> Result<(), storage::StorageError> {
    let body = "a".repeat(200);
    store.outbox().carried()?;
    for (page, from) in (0..n).step_by(100).enumerate() {
        let rows: Vec<_> = (from..n.min(from + 100))
            .map(|at| {
                let id = bench_trace::fixture::convex_id(at as usize);
                let row = object(&[
                    ("_creationTime", Value::Float64(1.0 + f64::from(at))),
                    ("run", text("after")),
                    ("n", count(at)),
                    ("body", text(&body)),
                ]);
                storage::AuthoritativeRow {
                    pairs: storage::Packed::default(),
                    table: "ceilings".to_owned(),
                    local_document_id: None,
                    server_document_id: id,
                    plain_hash: "h".to_owned(),
                    row: Some(value::Shared::from(&row)),
                    logical_clock: Some(1),
                    received_time: 1,
                }
            })
            .collect();
        let ids: Vec<String> = rows
            .iter()
            .map(|row| row.server_document_id.clone())
            .collect();
        store.remote().page().write(storage::RemotePageWrite {
            subscription: format!("page:{page}"),
            members: storage::Membership::whole(
                ids.iter().map(|id| ("ceilings", id.as_str(), "h")),
            ),
            projections: rows,
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
            carried: Vec::new(),
        })?;
    }
    Ok(())
}

/// A fresh core over the store `driven` closed at `dir`.
fn reopened(driven: Driven, dir: &Path, step: u32) -> Result<Driven, String> {
    let db = dir.join("device.db");
    Driven::after(driven.ended(), &db.to_string_lossy(), false, 8, step)
}
