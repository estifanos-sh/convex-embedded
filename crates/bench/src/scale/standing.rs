//! `standing`: a page's open stands as its subscription until its first change
//! (docs/spec/sync/pages.yaml, Watch), one counted gate a case.

use std::path::Path;

use remote::RemoteScope;
use storage::Value;

use super::driver::{carrying, entries, prepare, report, Deployment};
use super::rewatch::{entry, scoped};
use crate::fixture::device::schema;
use crate::HEAP;

fn opened(dir: &Path, name: &str, n: usize, rows: usize) -> Result<Deployment, String> {
    let mut deployment = entries(dir, name, n, None)?;
    deployment.wide = rows;
    deployment.drain()?;
    Ok(deployment)
}

fn opens(dir: &Path, n: usize) -> Result<(u64, usize, usize), String> {
    let mut deployment = entries(dir, &format!("opens-{n}"), n, None)?;
    let (usage, drained) = HEAP.measure(|| deployment.drain());
    drained?;
    Ok((usage.blocks, deployment.opens, deployment.asked))
}

fn rerun(at: usize, rows: usize, hash: &str) -> String {
    format!(
        r#"{{"pages":[{}],"spans":[{{"at":{at}}}]}}"#,
        Deployment::wide(at, rows, hash, Some(0))
    )
}

struct First {
    written: u64,
    asked: usize,
    fetches: usize,
    body: bool,
    stands: usize,
}

fn first(dir: &Path, rows: usize, moved: bool) -> Result<First, String> {
    let name = format!("first-{rows}-{moved}");
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let mut deployment = opened(dir, &name, 1, rows)?;
    let (query, _) = deployment
        .standing
        .first()
        .cloned()
        .ok_or("no open stands")?;
    let mut answer: serde_json::Value =
        serde_json::from_str(&rerun(0, rows, "z")).map_err(|error| error.to_string())?;
    if moved {
        answer["spans"][0]["moved"] = serde_json::Value::Bool(true);
    }
    deployment.hold_page(0, &Deployment::wide(0, rows, "z", Some(0)));
    let before = super::store::files(&path);
    let set = deployment.version.0;
    deployment.transition(set, &[(query, answer.to_string())]);
    deployment.drain()?;
    let body = deployment
        .store
        .doc()
        .image("notes", "r0")
        .map_err(|error| error.to_string())?
        .is_some_and(|image| {
            matches!(image, Value::Object(fields)
                if fields.get("title") == Some(&Value::String("changed".to_owned())))
        });
    Ok(First {
        written: super::store::files(&path).saturating_sub(before),
        asked: deployment.asked,
        fetches: deployment.fetches,
        body,
        stands: deployment.removed,
    })
}

fn unread(dir: &Path) -> Result<(usize, usize, bool), String> {
    let rows = 4;
    let mut deployment = opened(dir, "unread", 1, rows)?;
    let (query, _) = deployment
        .standing
        .first()
        .cloned()
        .ok_or("no open stands")?;
    let hash = "h";
    deployment.hold_page(0, &Deployment::wide(0, rows, hash, Some(0)));
    let before = deployment.results;
    let set = deployment.version.0;
    deployment.transition(set, &[(query, rerun(0, rows, hash))]);
    deployment.drain()?;
    let first = deployment.results - before;
    let (watch, _) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no watch follows")?;
    let before = deployment.results;
    let mut answer: serde_json::Value =
        serde_json::from_str(&Deployment::wide(0, rows, hash, Some(1)))
            .map_err(|error| error.to_string())?;
    answer["pageId"] = serde_json::Value::String("pg0".to_owned());
    let set = deployment.version.0;
    deployment.transition(set, &[(watch, answer.to_string())]);
    deployment.drain()?;
    let later = deployment.results - before;
    let landed = deployment
        .store
        .doc()
        .image("notes", "r0x1")
        .map_err(|error| error.to_string())?
        .is_some_and(|image| {
            matches!(image, Value::Object(fields)
                if fields.get("title") == Some(&Value::String("changed".to_owned())))
        });
    Ok((first, later, landed))
}

fn successor(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let name = format!("successor-{n}");
    let operations = opened(dir, &name, n, 1)?.retire();
    let (store, entropy) = super::driver::store(dir, &format!("{name}-next"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut next = carrying(store, entropy, n, operations)?;
    next.drain()?;
    let doc = next.store.doc();
    let mut landed = 0;
    for at in 0..n {
        let image = doc
            .image("notes", &format!("r{at}"))
            .map_err(|error| error.to_string())?;
        landed += usize::from(image.is_some());
    }
    Ok((next.opens, landed))
}

fn pieces(dir: &Path) -> Result<(usize, usize, usize), String> {
    const PIECES: usize = 2;
    let mut deployment = entries(dir, "piece-first", 1, None)?;
    deployment.pieced = 0..1;
    deployment.pieces = PIECES;
    deployment.drain()?;
    let (query, _) = deployment
        .standing
        .first()
        .cloned()
        .ok_or("no open stands")?;
    let ats = (0..=PIECES).map(|piece| 10_000 * piece).collect::<Vec<_>>();
    let pages = ats
        .iter()
        .map(|at| {
            let hash = if *at == 0 { "z" } else { "h" };
            let body = if *at == 0 { "changed" } else { "x" };
            let page = Deployment::page(None, *at, hash, body);
            deployment.hold_page(*at, &page);
            page
        })
        .collect::<Vec<_>>();
    let spans = ats
        .iter()
        .map(|at| format!(r#"{{"at":{at}}}"#))
        .collect::<Vec<_>>();
    let answer = format!(
        r#"{{"pages":[{}],"spans":[{}]}}"#,
        pages.join(","),
        spans.join(",")
    );
    let set = deployment.version.0;
    deployment.transition(set, &[(query, answer)]);
    deployment.drain()?;
    Ok((deployment.asked, deployment.fetches, deployment.refusals))
}

fn refused(dir: &Path) -> Result<(usize, usize), String> {
    let mut deployment = opened(dir, "refused-first", 1, 1)?;
    let (query, _) = deployment
        .standing
        .first()
        .cloned()
        .ok_or("no open stands")?;
    let set = deployment.version.0;
    deployment.transition(
        set,
        &[(
            query,
            r#"{"withheld":"gone","code":"EMBEDDED_INVALID_ARGUMENT"}"#.to_owned(),
        )],
    );
    deployment.drain()?;
    Ok((deployment.asked, deployment.refusals))
}

fn reconnect(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let mut deployment = opened(dir, &format!("reconnect-{n}"), n, 1)?;
    let opens = deployment.opens;
    deployment.reconnect()?;
    Ok((
        deployment.opens - opens,
        deployment.asked,
        deployment.standing.len(),
    ))
}

fn left(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let mut deployment = opened(dir, &format!("left-standing-{n}"), n, 1)?;
    let removed = deployment.removed;
    scoped(
        &mut deployment,
        3,
        RemoteScope {
            leave: (0..n).map(entry).collect(),
            ..RemoteScope::default()
        },
    )?;
    Ok((
        deployment.removed - removed,
        deployment.asked,
        deployment.standing.len(),
    ))
}

fn signed(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn wide(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[expect(clippy::too_many_lines, reason = "one gate after another")]
pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 200;
    let (small, opened_n, asked_n) = opens(dir, n)?;
    let (large, opened_m, asked_m) = opens(dir, 10 * n)?;
    let mut held = super::linear(
        "L2",
        "opens: answered in one frame",
        "allocations",
        200,
        small,
        large,
    );
    held &= report(
        "opens: reads",
        "opens answered",
        n,
        signed(opened_n),
        signed(opened_m),
        "one an entry",
        opened_n == n && opened_m == 10 * n,
    );
    held &= report(
        "opens: watches until a change",
        "rows reads",
        n,
        signed(asked_n),
        signed(asked_m),
        "= 0",
        asked_n == 0 && asked_m == 0,
    );
    let (rows, rows_m) = (100, 1_000);
    let (same, same_m) = (first(dir, rows, false)?, first(dir, rows_m, false)?);
    held &= report(
        "first change: written",
        "store bytes",
        rows,
        wide(same.written),
        wide(same_m.written),
        "<= 2x",
        same_m.written <= 2 * same.written.max(1),
    );
    for (gate, unit, at, at_m, bound, pass) in [
        (
            "first change: watches that follow",
            "rows reads",
            signed(same.asked),
            signed(same_m.asked),
            "= 1",
            same.asked == 1 && same_m.asked == 1,
        ),
        (
            "first change: rows the watch carries",
            "answers carrying a row",
            signed(same.fetches),
            signed(same_m.fetches),
            "= 0",
            same.fetches == 0 && same_m.fetches == 0,
        ),
        (
            "first change: the row landed",
            "rows changed",
            i64::from(same.body),
            i64::from(same_m.body),
            "= 1",
            same.body && same_m.body,
        ),
        (
            "first change: reads let go",
            "reads removed",
            signed(same.stands),
            signed(same_m.stands),
            "= 1",
            same.stands == 1 && same_m.stands == 1,
        ),
    ] {
        held &= report(gate, unit, rows, at, at_m, bound, pass);
    }
    let (moved, moved_m) = (first(dir, rows, true)?, first(dir, rows_m, true)?);
    held &= report(
        "moved span: watches that follow",
        "rows reads",
        rows,
        signed(moved.asked),
        signed(moved_m.asked),
        "= 2: the fallback, then its change's",
        moved.asked == 2 && moved_m.asked == 2,
    );
    held &= report(
        "moved span: written",
        "store bytes",
        rows,
        wide(moved.written),
        wide(moved_m.written),
        "<= 2x",
        moved_m.written <= 2 * moved.written.max(1),
    );
    held &= report(
        "moved span: the watch's answer",
        "answers carrying a row",
        rows,
        signed(moved.fetches),
        signed(moved_m.fetches),
        "= 1",
        moved.fetches == 1 && moved_m.fetches == 1,
    );
    held &= report(
        "moved span: the row landed",
        "rows changed",
        rows,
        i64::from(moved.body),
        i64::from(moved_m.body),
        "= 1",
        moved.body && moved_m.body,
    );
    let (asked, fetches, refusals) = pieces(dir)?;
    held &= report(
        "first change: pieces land together",
        "rows reads, carrying a row, refusals",
        1,
        signed(asked),
        signed(fetches + refusals),
        "3, then 0",
        asked == 3 && fetches + refusals == 0,
    );
    let (asked, refusals) = refused(dir)?;
    held &= report(
        "first change: withheld re-run",
        "rows reads, refusals",
        1,
        signed(asked),
        signed(refusals),
        "1, then 0",
        asked == 1 && refusals == 0,
    );
    let (first_results, later_results, landed) = unread(dir)?;
    held &= report(
        "first change: a result's hash unchanged answers again",
        "results reported, first change then later",
        1,
        signed(first_results),
        signed(later_results),
        "= 1, row landed",
        first_results == 1 && later_results == 1 && landed,
    );
    let (asked, landed) = successor(dir, n)?;
    held &= report(
        "a successor driver takes up its opens",
        "opens answered, rows landed",
        n,
        signed(asked),
        signed(landed),
        "both n",
        asked == n && landed == n,
    );
    let (again, swapped, standing) = reconnect(dir, n)?;
    let (again_m, swapped_m, standing_m) = reconnect(dir, 10 * n)?;
    for (gate, unit, at, at_m, bound, pass) in [
        (
            "reconnect: opens run again",
            "opens",
            signed(again),
            signed(again_m),
            "= 0",
            again == 0 && again_m == 0,
        ),
        (
            "reconnect: taken up as watches",
            "rows reads",
            signed(swapped),
            signed(swapped_m),
            "one an entry",
            swapped == n && swapped_m == 10 * n,
        ),
        (
            "reconnect: opens left standing",
            "opens",
            signed(standing),
            signed(standing_m),
            "= 0",
            standing == 0 && standing_m == 0,
        ),
    ] {
        held &= report(gate, unit, n, at, at_m, bound, pass);
    }
    let (gone, asked, standing) = left(dir, n)?;
    let (gone_m, asked_m, standing_m) = left(dir, 10 * n)?;
    for (gate, unit, at, at_m, bound, pass) in [
        (
            "leave: reads let go",
            "reads removed",
            signed(gone),
            signed(gone_m),
            "one an entry",
            gone == n && gone_m == 10 * n,
        ),
        (
            "leave: watches asked",
            "rows reads",
            signed(asked),
            signed(asked_m),
            "= 0",
            asked == 0 && asked_m == 0,
        ),
        (
            "leave: opens left standing",
            "opens",
            signed(standing),
            signed(standing_m),
            "= 0",
            standing == 0 && standing_m == 0,
        ),
    ] {
        held &= report(gate, unit, n, at, at_m, bound, pass);
    }
    Ok(held)
}
