//! The `halves` group: the two halves of a held page's split borrow the page's fingerprints
//! (docs/spec/sync/pages.yaml, Known, Lent). The deployment sends a half's row as its member alone
//! where the half's `known` names the row's fingerprint, and whole otherwise.
//!
//! - `borrowed`: a held page of `n` and `10n` rows, nothing changed, opened again as its two
//!   halves, the first ending at its `splitCursor` and the second at its last row. Gated: no row
//!   goes whole to either half.
//! - `lost`: the held page loses one member of each half between the halves' opens and their
//!   answers. Gated: a half reads at most twice, its second read naming nothing, the driver
//!   reports no diagnostic or refusal, and every row the halves list is held whole.
//! - `again`: as `lost`, the held page then losing one more member of each half before the halves
//!   read again. Gated: the same.
//! - `many`: `n` and `10n` held pages of one query, each split, and a half of each opened. Gated:
//!   each open examines at most twice as many pages for its lender at `10n` as at `n`, and each
//!   half names its own page's fingerprints (docs/spec/principles.yaml, Cost).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input, RemoteScope, RemoteSubscription};
use value::{Object, Value};

use super::driver::{Deployment, base64, holding_scope, unbase64};

const TABLE: &str = "notes";

/// Which of the held page's members it loses before its halves are answered.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Loss {
    None,
    /// One of each half's, between the halves' opens and their answers.
    Once,
    /// [`Self::Once`], and one more of each half's before the halves' second reads are answered.
    Again,
}

/// What a split of a held page of `n` rows cost its halves.
struct Split {
    /// The rows the deployment sent the halves whole.
    whole: u64,
    /// The most reads one half asked.
    reads: u64,
    /// The rows `0..n` the halves' memberships list and the store holds whole.
    held: u64,
    /// The fingerprints the halves' second reads named, and the diagnostics and refusals the
    /// driver reported.
    unclean: [u64; 2],
}

/// The rows page 0 asks for; page `id` asks for `id` more.
const PAGE: u32 = 64;

pub(super) fn row(at: usize) -> String {
    format!("r{at}")
}

/// The list's arguments as the page `id` of a paginated watch asks them: one pagination, so every
/// page's but its `paginationOpts` are the same, and those name one `id`
/// (docs/spec/sync/remote.yaml, Later). The pages differ by the rows they ask for.
pub(super) fn args(id: u32) -> Value {
    let mut pagination = Object::new();
    pagination.insert("numItems", Value::Float64(f64::from(PAGE + id)));
    pagination.insert("cursor", Value::Null);
    pagination.insert("id", Value::Float64(0.0));
    let mut args = Object::new();
    args.insert("n", Value::Float64(0.0));
    args.insert("paginationOpts", Value::Object(pagination));
    Value::Object(args)
}

pub(super) fn subscription(id: u32, end: Option<Value>) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: "notes:list".into(),
        pull_args: args(id),
        result_cache_key: format!("notes:list:{id}").into(),
        cursor: None,
        end: end.map(Box::new),
    })
}

/// An end at the boundary `at` (queries/pagination.yaml, Split).
pub(super) fn ending(at: (&str, &str)) -> Value {
    let mut boundary = Object::new();
    boundary.insert(at.0, Value::String(at.1.to_owned()));
    let mut end = Object::new();
    end.insert("boundary", Value::Object(boundary));
    Value::Object(end)
}

/// A sealed cursor whose position is `sealed` and whose last row is `last`.
pub(super) fn cursor(sealed: &str, last: usize) -> String {
    serde_json::json!({ "e": sealed, "k": [[row(last)]] }).to_string()
}

/// The page answering `rows`, each alone where `known` names its fingerprint in `prints` and whole
/// otherwise, its result continuing at `next`, done where `done`, and splitting at `split`: the
/// answer and the rows it sent whole.
pub(super) fn answer(
    rows: &[usize],
    (prints, known): (&BTreeMap<String, [u8; 8]>, &BTreeSet<[u8; 8]>),
    (next, done, split): (&str, bool, Option<&str>),
) -> (String, u64) {
    let mut whole = 0;
    let changes = rows
        .iter()
        .map(|at| {
            let id = row(*at);
            if let Some(print) = prints.get(&id).filter(|print| known.contains(*print)) {
                serde_json::json!({
                    "table": TABLE, "rowId": id, "print": { "$bytes": base64(print) },
                })
            } else {
                whole += 1;
                serde_json::json!({ "table": TABLE, "rowId": id, "fields": { "title": "g" } })
            }
        })
        .collect::<Vec<_>>();
    let mut result = serde_json::json!({
        "page": vec![serde_json::Value::Null; rows.len()],
        "isDone": done,
        "continueCursor": next,
    });
    if let Some(split) = split {
        result["splitCursor"] = serde_json::Value::from(split);
    }
    let listed = rows
        .iter()
        .enumerate()
        .map(|(place, at)| {
            serde_json::json!({ "path": format!("/page/{place}"), "table": TABLE, "rowId": row(*at) })
        })
        .collect::<Vec<_>>();
    let text = serde_json::json!({
        "changes": [changes],
        "files": [],
        "result": result,
        "resultRows": listed,
    });
    (text.to_string(), whole)
}

/// The page id a read asks as, and the fingerprints it names.
fn asked(request: &serde_json::Value) -> (u64, BTreeSet<[u8; 8]>) {
    let id = request["args"]["paginationOpts"]["numItems"]
        .as_u64()
        .map_or(0, |rows| rows.saturating_sub(u64::from(PAGE)));
    let known = request["known"]["$bytes"]
        .as_str()
        .map_or_else(Vec::new, unbase64)
        .as_chunks::<8>()
        .0
        .iter()
        .copied()
        .collect();
    (id, known)
}

/// The reads the driver put on the wire since `seen`, each with the page id it asks as and the
/// fingerprints it names.
pub(super) fn new_reads(
    deployment: &Deployment,
    seen: &mut BTreeSet<u64>,
) -> Vec<(u64, u64, BTreeSet<[u8; 8]>)> {
    deployment
        .reads
        .iter()
        .filter(|(query, _)| seen.insert(**query))
        .map(|(query, request)| {
            let (id, known) = asked(request);
            (*query, id, known)
        })
        .collect()
}

/// The held page's watch, answered with `rows`.
fn reanswer(deployment: &mut Deployment, rows: &[usize]) -> Result<(), String> {
    let query = deployment
        .reads
        .iter()
        .filter(|(_, request)| asked(request).0 == 0)
        .map(|(query, _)| *query)
        .next_back()
        .ok_or("the held page is not watched")?;
    let none = (&BTreeMap::new(), &BTreeSet::new());
    let last = rows.last().copied().unwrap_or(0);
    let (page, _) = answer(rows, none, (&cursor("e", last), true, None));
    let query_set = deployment.version.0;
    deployment.transition(query_set, &[(query, page)]);
    deployment.drain()
}

/// A held page landed whole, the deployment that answered it and the reads it has seen.
struct Landed {
    deployment: Deployment,
    seen: BTreeSet<u64>,
    /// The page's subscription.
    lender: String,
    /// The fingerprint the page holds of each of its rows.
    prints: BTreeMap<String, [u8; 8]>,
}

/// A held page of `n` rows landed whole, splitting at `splits`.
fn landed(dir: &Path, name: &str, n: usize, splits: &str) -> Result<Landed, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let mut deployment = holding_scope(dir, name, vec![subscription(0, None)])?;
    deployment.withheld = true;
    deployment.drain()?;
    let mut seen = BTreeSet::new();
    let opened = new_reads(&deployment, &mut seen);
    let [(open, 0, _)] = opened.as_slice() else {
        return Err("the held page did not open alone".to_owned());
    };
    let all = (0..n).collect::<Vec<_>>();
    let none = (&BTreeMap::new(), &BTreeSet::new());
    let (page, _) = answer(&all, none, (&cursor("e", n - 1), true, Some(splits)));
    let query_set = deployment.version.0;
    deployment.transition(query_set, &[(*open, page)]);
    deployment.drain()?;
    let held = deployment.store.remote().held();
    let lender = held
        .list()
        .map_err(failed)?
        .into_iter()
        .next()
        .ok_or("the held page did not land")?
        .subscription;
    let prints = held
        .prints(&lender)
        .map_err(failed)?
        .iter()
        .map(|print| (print.id.to_string(), print.print))
        .collect();
    Ok(Landed {
        deployment,
        seen,
        lender,
        prints,
    })
}

/// The rows `0..n` that a page other than `lender` lists and the store holds whole.
fn held_whole(deployment: &Deployment, lender: &str, n: usize) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let held = deployment.store.remote().held();
    let mut listed = BTreeSet::new();
    for page in held.list().map_err(failed)? {
        if page.subscription != lender {
            let members = held.members(&page.subscription).map_err(failed)?;
            listed.extend(members.into_iter().map(|member| member.server_document_id));
        }
    }
    let mut whole = 0;
    for at in 0..n {
        let id = row(at);
        let image = deployment.store.doc().image(TABLE, &id).map_err(failed)?;
        let titled = image
            .as_ref()
            .and_then(|image| image.get("title"))
            .and_then(Value::as_str)
            == Some("g");
        whole += u64::from(titled && listed.contains(&id));
    }
    Ok(whole)
}

/// A held page of `n` rows split into two halves, answered after the page loses what `loss` says.
fn split(dir: &Path, n: usize, loss: Loss) -> Result<Split, String> {
    let mid = n / 2 - 1;
    let splits = cursor("s", mid);
    let name = format!("halves-{n}-{}", loss as u8);
    let Landed {
        mut deployment,
        mut seen,
        lender,
        prints,
    } = landed(dir, &name, n, &splits)?;
    let halves = vec![
        subscription(1, Some(ending(("cursor", "s")))),
        subscription(2, Some(ending(("rowId", &row(n - 1))))),
    ];
    let ranges = [(0..=mid).collect::<Vec<_>>(), (mid + 1..n).collect()];
    let nexts = [splits, cursor("e", n - 1)];
    deployment.driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 3,
            command: Command::Scope(RemoteScope {
                hold: halves,
                leave: Vec::new(),
            }),
        },
    );
    deployment.drain()?;
    let mut kept = (0..n).collect::<Vec<_>>();
    let (mut whole, mut reads, mut named) = (0, [0; 2], 0);
    for round in 0..4 {
        let losing = match (loss, round) {
            (Loss::Once | Loss::Again, 0) => [1, mid + 2],
            (Loss::Again, 1) => [2, mid + 3],
            _ => [usize::MAX; 2],
        };
        if losing[0] != usize::MAX {
            kept.retain(|at| !losing.contains(at));
            reanswer(&mut deployment, &kept)?;
        }
        let mut updates = Vec::new();
        for (query, id, known) in new_reads(&deployment, &mut seen) {
            let Some(half) = id
                .checked_sub(1)
                .and_then(|half| usize::try_from(half).ok())
            else {
                continue;
            };
            let (Some(rows), Some(next)) = (ranges.get(half), nexts.get(half)) else {
                continue;
            };
            reads[half] += 1;
            if reads[half] > 1 {
                named += known.len() as u64;
            }
            let (page, sent) = answer(rows, (&prints, &known), (next, false, None));
            whole += sent;
            updates.push((query, page));
        }
        if updates.is_empty() {
            break;
        }
        let query_set = deployment.version.0;
        deployment.transition(query_set, &updates);
        deployment.drain()?;
    }
    if let Some(exit) = deployment.exit {
        return Err(format!("the driver ended {exit}"));
    }
    Ok(Split {
        whole,
        reads: reads.into_iter().max().unwrap_or(0),
        held: held_whole(&deployment, &lender, n)?,
        unclean: [
            named,
            (deployment.causes.len() + deployment.refused.len()) as u64,
        ],
    })
}

/// `n` held pages of one query, each of two rows and split at its first, and a half of each opened
/// ending at its page's split: the pages each open examined for its lender, and the fingerprints
/// the halves named.
fn many(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let pages = (0..n)
        .map(|at| subscription(u32::try_from(at).unwrap_or(0), None))
        .collect();
    let mut deployment = holding_scope(dir, &format!("halves-many-{n}"), pages)?;
    deployment.withheld = true;
    deployment.drain()?;
    let mut seen = BTreeSet::new();
    let none = (&BTreeMap::new(), &BTreeSet::new());
    let updates = new_reads(&deployment, &mut seen)
        .into_iter()
        .map(|(query, id, _)| {
            let at = usize::try_from(id).unwrap_or(0);
            let splits = cursor(&format!("s{at}"), 2 * at);
            let next = cursor(&format!("e{at}"), 2 * at + 1);
            let rows = [2 * at, 2 * at + 1];
            (query, answer(&rows, none, (&next, true, Some(&splits))).0)
        })
        .collect::<Vec<_>>();
    if updates.len() != n {
        return Err(format!("{} of {n} held pages opened", updates.len()));
    }
    let query_set = deployment.version.0;
    deployment.transition(query_set, &updates);
    deployment.drain()?;
    let halves = (0..n)
        .map(|at| {
            let id = u32::try_from(n + at).unwrap_or(0);
            subscription(id, Some(ending(("cursor", &format!("s{at}")))))
        })
        .collect();
    let before = remote::LENDERS.load(std::sync::atomic::Ordering::Relaxed);
    deployment.driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 3,
            command: Command::Scope(RemoteScope {
                hold: halves,
                leave: Vec::new(),
            }),
        },
    );
    deployment.drain()?;
    let examined = remote::LENDERS.load(std::sync::atomic::Ordering::Relaxed) - before;
    let named = new_reads(&deployment, &mut seen)
        .iter()
        .map(|(_, _, known)| known.len() as u64)
        .sum();
    Ok((examined / n as u64, named))
}

pub(super) fn line(
    name: &str,
    unit: &str,
    sizes: (u64, u64),
    counts: (u64, u64),
    bound: &str,
    pass: bool,
) -> bool {
    println!(
        "{}",
        super::gate("driver", name, unit, sizes, counts, bound, pass)
    );
    pass
}

pub(super) fn halves(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let sizes = (n as u64, 10 * n as u64);
    let [small, large] = [split(dir, n, Loss::None)?, split(dir, 10 * n, Loss::None)?];
    let mut held = line(
        "halves: a held page split, nothing changed",
        "rows sent whole to its halves",
        sizes,
        (small.whole, large.whole),
        "0",
        small.whole + large.whole == 0,
    );
    held &= line(
        "halves: a held page split, nothing changed, its halves hold every row",
        "rows held",
        sizes,
        (small.held, large.held),
        "every row",
        (small.held, large.held) == sizes,
    );
    for (loss, what) in [
        (
            Loss::Once,
            "losing one member of each half before they answer",
        ),
        (
            Loss::Again,
            "losing one member of each half before they answer and one more before they read again",
        ),
    ] {
        let [small, large] = [split(dir, n, loss)?, split(dir, 10 * n, loss)?];
        held &= line(
            &format!("halves: a held page split, {what}"),
            "reads a half, most",
            sizes,
            (small.reads, large.reads),
            "<= 2",
            small.reads <= 2 && large.reads <= 2,
        );
        held &= line(
            &format!("halves: a held page split, {what}, its halves read again naming nothing"),
            "fingerprints named",
            sizes,
            (small.unclean[0], large.unclean[0]),
            "0",
            small.unclean[0] + large.unclean[0] == 0,
        );
        held &= line(
            &format!("halves: a held page split, {what}, nothing reported"),
            "diagnostics and refusals",
            sizes,
            (small.unclean[1], large.unclean[1]),
            "0",
            small.unclean[1] + large.unclean[1] == 0,
        );
        held &= line(
            &format!("halves: a held page split, {what}, its halves hold every row"),
            "rows held",
            sizes,
            (small.held, large.held),
            "every row",
            (small.held, large.held) == sizes,
        );
    }
    let [(few, named), (most, all)] = [many(dir, n)?, many(dir, 10 * n)?];
    held &= line(
        "halves: a half opened of each of many held pages of one query",
        "pages examined for its lender, an open",
        sizes,
        (few, most),
        "<= 2x",
        most <= 2 * few.max(1),
    );
    held &= line(
        "halves: a half opened of each of many held pages of one query names its page's prints",
        "fingerprints named",
        sizes,
        (named, all),
        "two a half",
        named == 2 * n as u64 && all == 20 * n as u64,
    );
    Ok(held)
}
