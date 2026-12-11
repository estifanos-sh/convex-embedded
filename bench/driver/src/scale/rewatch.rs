//! `rewatch`: a store holding `n` pages opened again, the driver fed inputs as a host would and
//! a deployment played in process. The app subscribes every held query again, so every held page
//! is watched on connect, as Convex's client runs its query set again, and each watch answers in
//! one transition. The store's commits from the connect until every answer is taken up stay
//! those of one page whatever `n` is: an answer that changes nothing writes nothing, and one page
//! that changed costs its own write. Each count prints one `gate` line. When every page changed,
//! every answer is taken in the turn its transition arrives: one re-run asked per answer.
//!
//! `relaunch`: the same store opened again while the app subscribes one of its `n` queries: the
//! launch adds that query's watch alone, never one a held page the app did not ask for.
//!
//! `repacked`: the store is opened again under a pack whose hashes moved, so the app's watch reads
//! its retained result under another key than the held page filed it under. The page's watch
//! answers unchanged, which writes nothing, so the page is re-run and its result lands under the
//! key the watch reads.
//!
//! `rekeyed`: ten queries held, the single-page 3 and the three-page 5 and 6 repacked, with the
//! socket lost twice while their re-runs are under way. The store keeps one result per query,
//! under the key its watch reads; each page is re-run once, and the result under a moved key holds
//! the first of its pages at every step, never a later one without them.
//!
//! `unread`: a retained result whose last page left while its entry still read it is deleted
//! once the entry is released or reads another key, as one a page left is.
//!
//! `piece`: a split's later piece the store refuses is read again whole, once
//! (docs/spec/queries/watches.yaml, `StoreRefused`).
//!
//! `torn`: the pages of an entry answered together are one write, so a piece the store refuses
//! leaves none of them landed and no part naming a row its page never held; each is read again.
//!
//! `untaken`: a `rows` answer read before a delete whose settlement arrives first, which the store
//! takes nothing of, then the next; the page lands whole, held once, in the session and reopened
//! (docs/spec/sync/pages.yaml, Untaken).
//!
//! `carried`: two pages of an entry answered in one turn, one read before such a delete, or one
//! the store refuses: the store takes nothing of either, so neither part is confirmed live before
//! it lands, the driver names each as the store holds it, and both land once re-run.
//!
//! `left`: `n` watched queries left, then held again: no page closes or opens, each watch stops
//! and runs once again, and the fields their pages disclose stop being followed until they are
//! held again, then follow on from the seq the store holds (docs/spec/sync/pages.yaml, Closed);
//! a leave costs what it leaves, whatever later pages wait orphaned, and commits once: the parts
//! it stops and the partition's last valid transition (docs/spec/queries/pagination.yaml, Complete).
//!
//! `rehold`: a query left and held again while a re-run of another page is on the wire, its watch
//! never let go between: its page lands again by the watch's next answer.
//!
//! `reasked`: a handler's refusal of a held page, the watch held again naming it: the refusal
//! writes once and prints once, and its page answers for an applied write's release.
//!
//! `handover`: a page's watch answers a change, and the next change reaches the deployment while
//! the read naming what the page then holds is on the wire, unanswered: the replaced read's answer
//! lands the change, and one naming a row older than the page holds lands nothing.
//!
//! `deferral`: the page loses a row while the read subscribed again is unanswered: one read is let
//! go of and one subscribed until it answers, and its answer, listing the rows the page holds and
//! carrying none, swaps it once.
//!
//! `settled`: `handover`'s order, the read naming the page's older rows still unanswered when the
//! replaced read's answer lands newer ones, then answered through a split whose re-run lands the
//! older rows again, so the page holds what its watch names: the scope owes nothing once the
//! re-run lands (docs/spec/sync/status.yaml, Scope).
//!
//! docs/spec/sync/pages.yaml, Watch
//! docs/spec/sync/pages.yaml, Unchanged
//! docs/spec/sync/pages.yaml, Held
//! docs/spec/sync/pages.yaml, `CatchUp`

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input, RemoteScope, RemoteSubscription};
use storage::{EmbeddedStore, Value};

use super::driver::{Deployment, connected, open, queue, split, watching};

/// What a reopened store's first run cost: the store's commits and the bytes its files grew by,
/// and the driver's allocations and bytes allocated.
struct Rewatched {
    reads: usize,
    commits: u64,
    written: u64,
    blocks: u64,
    allocated: u64,
}

fn commits(store: &EmbeddedStore) -> Result<u64, String> {
    store
        .maintenance()
        .commits()
        .map_err(|error| error.to_string())
}

/// The first run of a reopened store holding `n` pages, the first `changed` of whose answers carry
/// a row, the first page's row holding a field a write follows when `followed`.
fn rewatched(dir: &Path, n: usize, changed: usize, followed: bool) -> Result<Rewatched, String> {
    let name = format!("rewatch-{n}-{changed}-{followed}");
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let seeded = if followed {
        super::driver::watching_rich(dir, &name, n)?
    } else {
        watching(dir, &name, n, None)?
    };
    let (store, pages) = seeded.close();
    if followed {
        store
            .fields()
            .grant_all(&[(
                "notes".to_owned(),
                "r0".to_owned(),
                "body".to_owned(),
                "00112233445566778899aabbccddeeff".to_owned(),
                0,
            )])
            .map_err(|error| error.to_string())?;
        super::lacked::logged(&store, "m1", "r0", "x")?;
    }
    let (driver, socket) = relaunch(&store, n)?;
    let before = (commits(&store)?, super::store::files(&path));
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket).holding(pages);
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    if deployment.watching.len() != n {
        return Err(format!(
            "{} of {n} held pages are watched again",
            deployment.watching.len()
        ));
    }
    let updates = deployment
        .watching
        .iter()
        .enumerate()
        .map(|(index, (query, id))| {
            let at = id.trim_start_matches("pg").parse::<usize>().unwrap_or(0);
            let answer = if index < changed {
                deployment.bodied(Some(id), at, "c", "changed")
            } else {
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#)
            };
            (*query, answer)
        })
        .collect::<Vec<_>>();
    let query_set = deployment.version.0;
    deployment.transition(query_set, &updates);
    let first = deployment.sent();
    let reads = first
        .iter()
        .map(|frame| frame.matches(r#""type":"Add""#).count())
        .sum();
    deployment.reply(&first)?;
    deployment.drain()?;
    if followed && deployment.feeds.is_empty() {
        return Err("no watch named the followed field".to_owned());
    }
    if deployment.fetches != changed {
        return Err(format!(
            "{} of {changed} changed pages were read",
            deployment.fetches
        ));
    }
    Ok(Rewatched {
        reads,
        commits: commits(&store)? - before.0,
        written: super::store::files(&path).saturating_sub(before.1),
        blocks: deployment.blocks,
        allocated: deployment.allocated,
    })
}

pub fn entry(at: usize) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: "notes:list".into(),
        pull_args: Value::Object(
            std::iter::once((
                "n".to_owned(),
                Value::Float64(f64::from(u32::try_from(at).unwrap_or(0))),
            ))
            .collect(),
        ),
        result_cache_key: format!("notes:list:{at}").into(),
        cursor: None,
        end: None,
    })
}

fn relaunch(
    store: &Arc<EmbeddedStore>,
    opens: usize,
) -> Result<(remote::RemoteDriver, u32), String> {
    let mut entropy = value::Entropy::new([7; 32]);
    let mut driver = open(
        Arc::clone(store),
        value::Entropy::new(entropy.read()),
        remote::Operations::default(),
    )?;
    for (call, command) in [
        (
            1,
            Command::Scope(RemoteScope {
                hold: (0..opens).map(entry).collect(),
                release: Vec::new(),
                leave: Vec::new(),
            }),
        ),
        (
            2,
            Command::Pull {
                local_progress: false,
            },
        ),
    ] {
        driver.input(value::Time::ZERO, Input::Call { call, command });
    }
    let socket = connected(&driver.effects()).ok_or("the reopened driver asked for no socket")?;
    Ok((driver, socket))
}

fn relaunched(dir: &Path, n: usize) -> Result<usize, String> {
    let seeded = watching(dir, &format!("relaunch-{n}"), n, None)?;
    let (store, pages) = seeded.close();
    let (driver, socket) = relaunch(&store, 1)?;
    let mut deployment = Deployment::new(driver, store, socket).holding(pages);
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    if !deployment.watching.iter().any(|(_, id)| id == "pg0") {
        return Err("the query the app subscribed is not watched".to_owned());
    }
    Ok(deployment.added)
}

/// A store holding one page opened again under a pack whose hashes moved: whether the result its
/// watch reads landed, and the re-runs it took.
fn repacked(dir: &Path) -> Result<(bool, usize), String> {
    let seeded = watching(dir, "repacked", 1, None)?;
    let (store, pages) = seeded.close();
    let moved = "notes:list:0:repacked";
    let mut entropy = value::Entropy::new([9; 32]);
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        remote::Operations::default(),
    )?;
    let hold = vec![Arc::new(RemoteSubscription {
        pull_fn: "notes:list".into(),
        pull_args: Value::Object(std::iter::once(("n".to_owned(), Value::Float64(0.0))).collect()),
        result_cache_key: moved.into(),
        cursor: None,
        end: None,
    })];
    for (call, command) in [
        (
            1,
            Command::Scope(RemoteScope {
                hold,
                release: Vec::new(),
                leave: Vec::new(),
            }),
        ),
        (
            2,
            Command::Pull {
                local_progress: false,
            },
        ),
    ] {
        driver.input(value::Time::ZERO, Input::Call { call, command });
    }
    let socket = connected(&driver.effects()).ok_or("the reopened driver asked for no socket")?;
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket).holding(pages);
    deployment.rerunning = true;
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    let updates = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    let query_set = deployment.version.0;
    deployment.transition(query_set, &updates);
    deployment.drain()?;
    let landed = store
        .result()
        .read(moved)
        .map_err(|error| error.to_string())?
        .is_some();
    Ok((landed, deployment.reruns))
}

/// The rows of the result at `key`, by row id, none while the store holds no such result.
fn rows(store: &EmbeddedStore, key: &str) -> Result<Vec<String>, String> {
    Ok(store
        .result()
        .read(key)
        .map_err(|error| error.to_string())?
        .map_or_default(|entry| entry.rows.into_iter().map(|row| row.row_id).collect()))
}

/// Whether the result at `key` holds a leading run of `expected`, every row of it.
fn leading(store: &EmbeddedStore, key: &str, expected: &[String]) -> Result<bool, String> {
    let rows = rows(store, key)?;
    Ok(rows.len() <= expected.len() && rows[..] == expected[..rows.len()])
}

/// What the rekeyed queries left: the results the store holds of the two keys each query was
/// ever read under, the pages re-run, and whether the moved results led with their first pages at
/// every step.
fn rekeyed(dir: &Path) -> Result<(usize, Vec<String>, bool), String> {
    let seeded = split(dir, "rekeyed", 10, None, 5..7, 2)?;
    let (store, pages) = seeded.close();
    let mut entropy = value::Entropy::new([11; 32]);
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        remote::Operations::default(),
    )?;
    let moved = [3, 5, 6];
    let hold = (0..10)
        .map(|at| RemoteSubscription {
            pull_fn: "notes:list".into(),
            pull_args: Value::Object(
                std::iter::once(("n".to_owned(), Value::Float64(f64::from(at)))).collect(),
            ),
            result_cache_key: if moved.contains(&at) {
                format!("notes:list:{at}:moved")
            } else {
                format!("notes:list:{at}")
            }
            .into(),
            cursor: None,
            end: None,
        })
        .map(Arc::new)
        .collect();
    for (call, command) in [
        (
            1,
            Command::Scope(RemoteScope {
                hold,
                release: Vec::new(),
                leave: Vec::new(),
            }),
        ),
        (
            2,
            Command::Pull {
                local_progress: false,
            },
        ),
    ] {
        driver.input(value::Time::ZERO, Input::Call { call, command });
    }
    let socket = connected(&driver.effects()).ok_or("the reopened driver asked for no socket")?;
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket).holding(pages);
    deployment.rerunning = true;
    deployment.offset = 50_000;
    let chain = |at: usize| {
        (0..3)
            .map(|piece| format!("r{}", at + 10_000 * piece))
            .collect::<Vec<_>>()
    };
    let mut ordered = true;
    for stall in [Some(1), Some(2), None] {
        deployment.stall = stall;
        if deployment.answered.is_empty() {
            deployment.input(Input::Connected {
                socket,
                result: Ok(()),
            });
            deployment.drain()?;
        } else {
            deployment.reconnect()?;
        }
        for at in [5, 6] {
            ordered &= leading(&store, &format!("notes:list:{at}:moved"), &chain(at))?;
        }
    }
    let mut left = 0;
    for at in 0..10 {
        let keys = [format!("notes:list:{at}"), format!("notes:list:{at}:moved")];
        left += keys
            .iter()
            .filter(|key| rows(&store, key).is_ok_and(|rows| !rows.is_empty()))
            .count();
    }
    for at in [5, 6] {
        ordered &= rows(&store, &format!("notes:list:{at}:moved"))? == chain(at);
    }
    Ok((left, deployment.answered, ordered))
}

/// The results the store holds of `keys`.
fn held(store: &EmbeddedStore, keys: &[&str]) -> Result<usize, String> {
    let mut held = 0;
    for key in keys {
        held += usize::from(
            store
                .result()
                .read(key)
                .map_err(|error| error.to_string())?
                .is_some(),
        );
    }
    Ok(held)
}

/// Three queries held, two of whose pages leave on a moved pin while their results are still
/// read. The first's page opens again refused, so it holds none while it is read under another
/// key twice; the second's opens again and is released. Of the five keys the three were read
/// under, only the third's keeps a result.
fn unread(dir: &Path) -> Result<usize, String> {
    let mut deployment = watching(dir, "unread", 3, None)?;
    let store = Arc::clone(&deployment.store);
    let entry = |at: u32, key: &str| {
        Arc::new(RemoteSubscription {
            pull_fn: "notes:list".into(),
            pull_args: Value::Object(
                std::iter::once(("n".to_owned(), Value::Float64(f64::from(at)))).collect(),
            ),
            result_cache_key: key.into(),
            cursor: None,
            end: Some(Box::new(Value::Object(
                std::iter::once((
                    "boundary".to_owned(),
                    Value::Object(
                        std::iter::once(("rowId".to_owned(), Value::String("past".to_owned())))
                            .collect(),
                    ),
                ))
                .collect(),
            ))),
        })
    };
    deployment.offset = 100;
    deployment.withhold = Some("pg100".to_owned());
    let writes = [
        (
            vec![entry(0, "notes:list:0"), entry(1, "notes:list:1")],
            Vec::new(),
        ),
        (
            vec![entry(0, "notes:list:0:a")],
            vec![entry(1, "notes:list:1")],
        ),
        (vec![entry(0, "notes:list:0:b")], Vec::new()),
    ];
    for (call, (hold, release)) in (3..).step_by(2).zip(writes) {
        deployment.input(Input::Call {
            call,
            command: Command::Scope(RemoteScope {
                hold,
                release,
                leave: Vec::new(),
            }),
        });
        deployment.input(Input::Call {
            call: call + 1,
            command: Command::Pull {
                local_progress: false,
            },
        });
        deployment.drain()?;
    }
    held(
        &store,
        &[
            "notes:list:0",
            "notes:list:0:a",
            "notes:list:0:b",
            "notes:list:1",
            "notes:list:2",
        ],
    )
}

/// The whole re-runs asked before the socket was lost, the piece's answers, and its query's rows
/// while the re-read was on the wire and once it landed.
fn piece(dir: &Path) -> Result<(usize, usize, Vec<String>, Vec<String>), String> {
    let (store, entropy) = super::driver::store(dir, "piece")?;
    super::driver::prepare(&store, &crate::fixture::device::schema())
        .map_err(|error| error.to_string())?;
    let mut deployment = super::driver::entered(store, entropy, 3)?;
    deployment.pieced = 1..2;
    deployment.pieces = 2;
    deployment.tampered = Some(10_001);
    deployment.rerunning = true;
    deployment.stall = Some(0);
    deployment.drain()?;
    let asked = deployment.whole;
    let meanwhile = rows(&deployment.store, "notes:list:1")?;
    deployment.stall = None;
    deployment.reconnect()?;
    let landed = rows(&deployment.store, "notes:list:1")?;
    let answers = deployment
        .answered
        .iter()
        .filter(|id| *id == "pg10001")
        .count();
    Ok((asked, answers, meanwhile, landed))
}

fn piece_gate(dir: &Path) -> Result<bool, String> {
    let (asked, answers, meanwhile, landed) = piece(dir)?;
    let chain = ["r1", "r10001", "r20001"].map(str::to_owned);
    let prefix = meanwhile.len() < chain.len() && meanwhile[..] == chain[..meanwhile.len()];
    let whole = landed == chain;
    println!(
        "piece: {asked} whole re-runs asked, {answers} answers; result {} meanwhile, {} landed",
        meanwhile.join(","),
        landed.join(",")
    );
    let held = asked == 1 && answers == 2 && prefix && whole;
    println!(
        "{}",
        super::gate(
            "H4",
            "piece: a refused piece is read again whole once",
            "answers of the piece, results whole after it",
            (2, 1),
            (small(answers), small(usize::from(prefix && whole))),
            "= 2, 1",
            held
        )
    );
    Ok(held)
}

fn torn_page(
    position: &str,
    at: usize,
    table: &str,
) -> (storage::RemoteHeldPage, storage::RemotePageWrite) {
    let subscription = format!("page:{at}");
    let member = storage::RemoteMember {
        table: table.to_owned(),
        server_document_id: format!("r{at}"),
    };
    let holding = storage::PageRow {
        member: member.clone(),
        files: Vec::new(),
        grants: Vec::new(),
    };
    let record = storage::RemoteHeldPage {
        subscription: subscription.clone(),
        scope: "notes:list:1".to_owned(),
        function: "notes:list".to_owned(),
        args: Value::Object(value::Object::new()),
        position: position.to_owned(),
        answered: true,
        cursor: Some(format!("c{at}")),
        last: Some(format!("r{at}")),
        result_key: "notes:list:1".to_owned(),
        prints: Vec::new().into(),
        part: Some(format!("{at:064}")),
        owed: false,
        seam: Some(Value::Object(value::Object::new())),
        closing: false,
    };
    let projection = storage::AuthoritativeRow {
        table: table.to_owned(),
        ..super::driver::disclosing(&holding)
    };
    let write = storage::RemotePageWrite {
        withheld: Vec::new(),
        subscription,
        members: storage::Membership::Whole(vec![member]),
        projections: vec![projection],
        holdings: vec![holding],
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    };
    (record, write)
}

fn torn_part(record: &storage::RemoteHeldPage, at: usize, table: &str) -> storage::ResultEntry {
    let mut skeleton = value::Object::new();
    skeleton.insert("page", Value::Array(vec![Value::Null]));
    skeleton.insert("isDone", Value::Boolean(false));
    skeleton.insert("continueCursor", Value::String(format!("c{at}")));
    storage::ResultEntry::new(
        record.result_key.clone(),
        record.position.clone(),
        Value::Object(skeleton),
        vec![storage::ResultRow {
            path: "/page/0".to_owned(),
            table: table.to_owned(),
            row_id: format!("r{at}"),
            keys: Vec::new(),
        }],
        Some(record.subscription.clone()),
    )
}

/// docs/spec/sync/pages.yaml, Untaken
fn torn(dir: &Path) -> Result<(Option<usize>, usize, usize), String> {
    let (store, _) = super::driver::store(dir, "torn")?;
    let refused = (|| {
        super::driver::prepare(&store, &crate::fixture::device::schema())?;
        let pages = [
            ("0002", 20_001, "notes"),
            ("0001", 10_001, "foreign"),
            ("", 1, "notes"),
        ];
        let mut unit = Vec::with_capacity(pages.len());
        let mut parts = Vec::with_capacity(pages.len());
        for (position, at, table) in pages {
            let (record, page) = torn_page(position, at, table);
            let receipt = storage::RemotePageReceipt {
                page_id: value::Hex::encode(
                    &value::Domain::PAGE_ID.hash(record.subscription.as_bytes()),
                ),
            };
            parts.push(torn_part(&record, at, table));
            unit.push(storage::RemoteHeldWrite {
                page,
                receipt,
                record,
            });
        }
        parts.reverse();
        if let Some(last) = unit.last_mut() {
            last.page.results = parts;
        }
        let mut units = vec![storage::RemoteHeldUnit {
            pages: unit,
            written: None,
        }];
        store.remote().held().write(&mut units)?;
        Ok(match units.pop().and_then(|unit| unit.written) {
            Some(storage::HeldWritten::Refused { at, .. }) => Some(at),
            Some(storage::HeldWritten::Landed(_) | storage::HeldWritten::Stale) | None => None,
        })
    })()
    .map_err(|error: storage::StorageError| error.to_string())?;
    let held = store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?;
    Ok((refused, held.len(), rows(&store, "notes:list:1")?.len()))
}

fn restored(dir: &Path) -> Result<Vec<String>, String> {
    let (store, entropy) = super::driver::store(dir, "restored")?;
    super::driver::prepare(&store, &crate::fixture::device::schema())
        .map_err(|error| error.to_string())?;
    let mut deployment = super::driver::entered(store, entropy, 3)?;
    deployment.pieced = 1..2;
    deployment.pieces = 2;
    deployment.tampered = Some(10_001);
    deployment.rerunning = true;
    deployment.stall = Some(0);
    deployment.drain()?;
    let (store, pages) = deployment.close();
    let (driver, socket) = relaunch(&store, 3)?;
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket).holding(pages);
    deployment.pieced = 1..2;
    deployment.pieces = 2;
    deployment.rerunning = true;
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    rows(&store, "notes:list:1")
}

fn torn_gate(dir: &Path) -> Result<bool, String> {
    let (refused, pages, listed) = torn(dir)?;
    let landed = restored(dir)?;
    println!(
        "torn: the store refused the page at {} of 3 written together, holding {pages} of them and {listed} rows of their result; landed after a relaunch [{}]",
        refused.map_or_else(|| "none".to_owned(), |at| at.to_string()),
        landed.join(",")
    );
    let whole = landed == ["r1", "r10001", "r20001"];
    let held = refused == Some(1) && pages + listed == 0 && whole;
    println!(
        "{}",
        super::gate(
            "H4",
            "torn: pages written together land together or not at all",
            "pages and result rows the store holds of a write it refused a page of",
            (0, 1),
            (small(pages + listed), small(usize::from(whole))),
            "= 0, whole after a relaunch",
            held
        )
    );
    Ok(held)
}

/// The rows the page of `notes:list:0` fingerprints, its result names, and of `rows` the store
/// holds.
fn holding(store: &EmbeddedStore, rows: &[&str]) -> Result<[Vec<String>; 3], String> {
    let held = store.remote().held();
    let mut printed = Vec::new();
    for page in held.list().map_err(|error| error.to_string())? {
        if page.result_key != "notes:list:0" {
            continue;
        }
        let prints = held
            .prints(&page.subscription)
            .map_err(|error| error.to_string())?;
        printed.extend(prints.iter().map(|print| print.id.to_string()));
    }
    printed.sort();
    let mut listed = self::rows(store, "notes:list:0")?;
    listed.sort();
    let mut documents = Vec::new();
    for row in rows {
        if store
            .doc()
            .image("notes", row)
            .map_err(|error| error.to_string())?
            .is_some()
        {
            documents.push((*row).to_owned());
        }
    }
    documents.sort();
    Ok([printed, listed, documents])
}

fn change(put: &[&str], gone: &[&str], rows: &[&str], hash: &str) -> String {
    let named = |row: &&str| format!(r#"{{"table":"notes","rowId":"{row}"}}"#);
    let puts = put
        .iter()
        .map(|row| format!(r#"{{"table":"notes","rowId":"{row}","fields":{{"body":"{hash}"}}}}"#))
        .collect::<Vec<_>>();
    let listed = rows
        .iter()
        .enumerate()
        .map(|(at, row)| format!(r#"{{"path":"/page/{at}","table":"notes","rowId":"{row}"}}"#))
        .collect::<Vec<_>>();
    format!(
        r#"{{"pageId":"pg0","removed":[{}],"changes":[[{}]],"files":[],"result":{{"page":[{}],"isDone":true,"continueCursor":"c"}},"resultRows":[{}],"resultHash":"{hash}"}}"#,
        gone.iter().map(named).collect::<Vec<_>>().join(","),
        puts.join(","),
        vec!["null"; rows.len()].join(","),
        listed.join(",")
    )
}

struct Untaken {
    reruns: usize,
    answers: usize,
    session: [Vec<String>; 3],
    reopened: [Vec<String>; 3],
}

fn untaken(dir: &Path) -> Result<Untaken, String> {
    let (one, three) = (
        super::store::convex_id(900_001),
        super::store::convex_id(900_003),
    );
    let (one, three) = (one.as_str(), three.as_str());
    let mut deployment = watching(dir, "untaken", 1, None)?;
    let (query, _) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let query_set = deployment.version.0;
    deployment.transition(
        query_set,
        &[(query, change(&[one], &[], &["r0", one], "z"))],
    );
    deployment.drain()?;
    queue(&deployment.store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    deployment.rerunning = true;
    deployment.serving = true;
    deployment.answered.clear();
    deployment.reruns = 0;
    deployment.commit(&format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[[{{"table":"notes","rowId":"{one}"}}]],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    ));
    let query = deployment.watch("pg0").ok_or("the page is not watched")?;
    for answer in [
        change(&[one, three], &[], &["r0", one, three], "a"),
        change(&[], &[one], &["r0", three], "b"),
    ] {
        deployment.transition(query_set, &[(query, answer)]);
    }
    deployment.drain()?;
    deployment.transition(query_set, &[]);
    deployment.drain()?;
    let rows = ["r0", one, three];
    let session = holding(&deployment.store, &rows)?;
    let (reruns, answers) = (deployment.reruns, deployment.answered.len());
    let (store, pages) = deployment.close();
    let (driver, socket) = relaunch(&store, 1)?;
    let mut reopened = Deployment::new(driver, Arc::clone(&store), socket).holding(pages);
    reopened.rerunning = true;
    reopened.serving = true;
    reopened.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    reopened.drain()?;
    Ok(Untaken {
        reruns,
        answers,
        session,
        reopened: holding(&store, &rows)?,
    })
}

fn untaken_gate(dir: &Path) -> Result<bool, String> {
    let Untaken {
        reruns,
        answers,
        session,
        reopened,
    } = untaken(dir)?;
    let mut whole = vec!["r0".to_owned(), super::store::convex_id(900_003)];
    whole.sort();
    let lands = |held: &[Vec<String>; 3]| held.iter().all(|rows| *rows == whole);
    let [printed, listed, documents] =
        [0, 1, 2].map(|at| format!("{} then {}", session[at].join(","), reopened[at].join(",")));
    println!(
        "untaken: {reruns} re-runs, {answers} answered; prints {printed}; result {listed}; documents {documents}"
    );
    let whole = lands(&session) && lands(&reopened);
    let landed = reruns == 1 && answers == 1 && whole;
    println!(
        "{}",
        super::gate(
            "H4",
            "untaken: the page lands whole after a write the store took nothing of",
            "re-runs answered after it, pages holding both rows",
            (1, 1),
            (small(answers), small(usize::from(whole))),
            "= 1",
            landed
        )
    );
    Ok(landed)
}

/// What `carried` counted; `lacking`, `apart` before the re-runs, `reopened` offline.
struct Carried {
    live: usize,
    held: usize,
    reruns: usize,
    lacking: usize,
    reopened: usize,
    apart: usize,
}

/// docs/spec/sync/pages.yaml, Untaken: two pages of an entry answered in one turn, `deleted`'s
/// answer, or both when `both`, read before a delete this replica settled, both writes applied
/// and no re-run answered.
fn carry(dir: &Path, name: &str, deleted: usize, both: bool) -> Result<Deployment, String> {
    let (one, three) = (
        super::store::convex_id(900_001),
        super::store::convex_id(900_003),
    );
    let (one, three) = (one.as_str(), three.as_str());
    let mut deployment = split(dir, name, 1, None, 0..1, 1)?;
    let query_set = deployment.version.0;
    let other = 10_000 - deleted;
    let (row, other_row) = (format!("r{deleted}"), format!("r{other}"));
    let (row, other_row) = (row.as_str(), other_row.as_str());
    let query = deployment
        .watch(&format!("pg{deleted}"))
        .ok_or("the page is not watched")?;
    deployment.transition(query_set, &[(query, change(&[one], &[], &[row, one], "z"))]);
    deployment.drain()?;
    queue(&deployment.store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    deployment.reruns = 0;
    deployment.commit(&format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[[{{"table":"notes","rowId":"{one}"}}]],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    ));
    let (Some(query), Some(sibling)) = (
        deployment.watch(&format!("pg{deleted}")),
        deployment.watch(&format!("pg{other}")),
    ) else {
        return Err("the pages are not watched".to_owned());
    };
    deployment.transition(
        query_set,
        &[
            (query, change(&[one, three], &[], &[row, one, three], "a")),
            (
                sibling,
                if both {
                    change(&[other_row, one], &[], &[other_row, one], "s")
                } else {
                    change(&[other_row], &[], &[other_row], "s")
                },
            ),
        ],
    );
    let mut gone = vec![(query, change(&[], &[one], &[row, three], "b"))];
    if both {
        gone.push((sibling, change(&[], &[one], &[other_row], "t")));
    }
    deployment.transition(query_set, &gone);
    deployment.drain()?;
    deployment.transition(query_set, &[]);
    deployment.drain()?;
    Ok(deployment)
}

fn carried(dir: &Path, deleted: usize, both: bool) -> Result<Carried, String> {
    let name = format!("carried-{deleted}-{both}");
    let mut deployment = carry(dir, &name, deleted, both)?;
    let live = unpartitioned(&deployment, true)?;
    let before = lacking(&deployment.store)?;
    let apart = misnamed(&deployment)?;
    deployment.serving = true;
    deployment.unpark()?;
    deployment.transition(deployment.version.0, &[]);
    deployment.drain()?;
    let (store, _) = carry(dir, &format!("{name}-offline"), deleted, both)?.close();
    let (driver, _) = relaunch(&store, 1)?;
    drop(driver);
    Ok(Carried {
        live,
        held: unpartitioned(&deployment, false)?,
        reruns: deployment.reruns,
        lacking: before,
        apart,
        reopened: lacking(&store)?,
    })
}

/// The rows the store's held parts name that it holds neither live nor deleted.
fn lacking(store: &EmbeddedStore) -> Result<usize, String> {
    let keys = store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|record| record.part.is_some())
        .map(|record| record.result_key)
        .collect::<std::collections::BTreeSet<_>>();
    let mut lacked = std::collections::BTreeSet::new();
    for key in keys {
        let Some(entry) = store
            .result()
            .read(&key)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        for row in entry.rows {
            let mapping = match value::RowId::decode(&row.row_id) {
                Some(id) => Some(
                    store
                        .id()
                        .mapping(&row.table, id)
                        .map_err(|error| error.to_string())?
                        .map(|mapping| mapping.mapping),
                ),
                None => None,
            };
            let deleted = matches!(
                mapping,
                Some(Some(storage::IdMappingContent::Deleted { .. }))
            );
            let unmapped = matches!(mapping, Some(None | Some(storage::IdMappingContent::Local)));
            if unmapped
                || (!deleted
                    && store
                        .doc()
                        .image(&row.table, &row.row_id)
                        .map_err(|error| error.to_string())?
                        .is_none())
            {
                lacked.insert((row.table, row.row_id));
            }
        }
    }
    Ok(lacked.len())
}

fn stalled(deployment: &Deployment) -> Result<Vec<String>, String> {
    let stall = deployment.stall();
    let pages = stall
        .split(" | ")
        .find_map(|part| part.strip_prefix("rows: "))
        .ok_or("the stall prints no rows")?
        .split("; ")
        .filter(|line| line.contains(" part="))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if pages.len() < 2 {
        return Err(format!("the stall names {} pages of 2", pages.len()));
    }
    Ok(pages)
}

/// The held pages whose part the driver and the store's record name differently.
fn misnamed(deployment: &Deployment) -> Result<usize, String> {
    let records = deployment
        .store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?;
    let mut apart = 0;
    for line in stalled(deployment)? {
        let page = line.split(' ').next().unwrap_or_default();
        let part = line
            .split(' ')
            .find_map(|field| field.strip_prefix("part="))
            .ok_or("a stalled page prints no part")?;
        let record = records
            .iter()
            .find(|record| record.subscription.ends_with(page))
            .ok_or_else(|| format!("the store holds no record of {page}"))?;
        apart += usize::from(record.part.as_deref().unwrap_or("-") != part);
    }
    Ok(apart)
}

/// The held pages, those confirmed live when `live`, whose record in the store holds no part.
fn unpartitioned(deployment: &Deployment, live: bool) -> Result<usize, String> {
    let records = deployment
        .store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?;
    Ok(stalled(deployment)?
        .iter()
        .filter(|line| !live || line.contains(" live=true"))
        .filter_map(|line| line.split(' ').next())
        .filter(|page| {
            records
                .iter()
                .any(|record| record.subscription.ends_with(page) && record.part.is_none())
        })
        .count())
}

struct Beside {
    apart: usize,
    bare: usize,
    kept: bool,
    landed: bool,
    whole: usize,
    refusals: usize,
    quiet: bool,
}

/// docs/spec/queries/watches.yaml, `StoreRefused`
fn beside(dir: &Path, first: bool) -> Result<Beside, String> {
    let three = super::store::convex_id(900_003);
    let name = format!("carried-refused-{first}");
    let mut deployment = split(dir, &name, 1, None, 0..1, 1)?;
    let query_set = deployment.version.0;
    let records = |deployment: &Deployment| {
        deployment
            .store
            .remote()
            .held()
            .list()
            .map_err(|error| error.to_string())
    };
    let before = records(&deployment)?;
    let opened = before
        .iter()
        .min_by(|a, b| a.subscription.cmp(&b.subscription))
        .is_some_and(|record| record.position.is_empty());
    let refused = if opened == first { 0 } else { 10_000 };
    let other = 10_000 - refused;
    let (Some(query), Some(sibling)) = (
        deployment.watch(&format!("pg{refused}")),
        deployment.watch(&format!("pg{other}")),
    ) else {
        return Err("the pages are not watched".to_owned());
    };
    let foreign = format!(
        r#"{{"pageId":"pg0","removed":[],"changes":[[{{"table":"foreign","rowId":"f0","fields":{{"body":"a"}}}}]],"files":[],"result":{{"page":[null,null],"isDone":true,"continueCursor":"c"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"r{refused}"}},{{"path":"/page/1","table":"foreign","rowId":"f0"}}],"resultHash":"f"}}"#
    );
    let row = format!("r{other}");
    deployment.refusals = 0;
    deployment.transition(
        query_set,
        &[
            (query, foreign),
            (sibling, change(&[&row, &three], &[], &[&row, &three], "s")),
        ],
    );
    deployment.drain()?;
    let apart = misnamed(&deployment)?;
    let after = records(&deployment)?;
    let bare = after
        .iter()
        .filter(|record| record.answered && record.part.is_none())
        .count();
    let held = |records: &[storage::RemoteHeldPage]| {
        records
            .iter()
            .find(|record| record.position.is_empty() == (other == 0))
            .map(|record| (record.answered, record.part.clone()))
    };
    let kept = held(&after) == held(&before) && held(&after).is_some_and(|(answered, _)| answered);
    deployment.whole = 0;
    deployment.serving = true;
    deployment.unpark()?;
    deployment.transition(deployment.version.0, &[]);
    deployment.drain()?;
    let reruns = deployment.reruns;
    deployment.transition(deployment.version.0, &[]);
    deployment.drain()?;
    let landed = deployment
        .store
        .doc()
        .image("notes", &three)
        .map_err(|error| error.to_string())?
        .is_some()
        && held(&records(&deployment)?) == Some((true, Some("s".to_owned())));
    Ok(Beside {
        apart,
        bare,
        kept,
        landed,
        whole: deployment.whole,
        refusals: deployment.refusals,
        quiet: deployment.reruns == reruns,
    })
}

/// docs/spec/sync/pages.yaml, Untaken
fn replaced(dir: &Path) -> Result<(usize, usize), String> {
    let hosted = super::store::convex_id(900_003);
    let mut deployment = split(dir, "carried-replaced", 1, None, 0..1, 1)?;
    queue(&deployment.store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    deployment
        .mints
        .insert(crate::fixture::minted("notes", 0), hosted.clone());
    deployment.resolves = Some(Vec::new());
    let last = deployment
        .store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|record| record.subscription)
        .min()
        .and_then(|key| key.strip_prefix("page:").map(str::to_owned))
        .ok_or("the store holds no page")?;
    let (Some(query), Some(sibling)) = (deployment.watch("pg0"), deployment.watch("pg10000"))
    else {
        return Err("the pages are not watched".to_owned());
    };
    deployment.transition(
        deployment.version.0,
        &[
            (query, change(&["r0", &hosted], &[], &["r0", &hosted], "a")),
            (sibling, change(&["r10000"], &[], &["r10000"], "s")),
        ],
    );
    deployment.drain()?;
    let resolves = deployment
        .resolves
        .take()
        .filter(|held| !held.is_empty())
        .ok_or("the staged write asked no resolve")?;
    deployment.discard(&last)?;
    deployment.transition(deployment.version.0, &resolves);
    deployment.drain()?;
    deployment.serving = true;
    deployment.unpark()?;
    deployment.transition(deployment.version.0, &[]);
    deployment.drain()?;
    let staged = stalled(&deployment)?
        .iter()
        .filter(|line| line.contains(" fresh=true"))
        .count();
    Ok((staged, misnamed(&deployment)?))
}

fn carried_gate(dir: &Path) -> Result<bool, String> {
    let (first, second, both) = (
        carried(dir, 0, false)?,
        carried(dir, 10_000, false)?,
        carried(dir, 0, true)?,
    );
    let line = |carried: &Carried| {
        format!(
            "{} confirmed live holding no part, {} holding none after {} re-runs, {} rows its parts name the store lacks, {} reopened offline, {} pages whose part the driver and the store name apart",
            carried.live,
            carried.held,
            carried.reruns,
            carried.lacking,
            carried.reopened,
            carried.apart
        )
    };
    println!(
        "carried: the first page's answer read before the delete: {}; the second's: {}; both: {}",
        line(&first),
        line(&second),
        line(&both)
    );
    let held = first.live + second.live + both.live + first.held + second.held + both.held == 0;
    println!(
        "{}",
        super::gate(
            "H4",
            "carried: a part a write the store took nothing of carried is not confirmed live",
            "pages confirmed live, then held, with no part landed",
            (1, 1),
            (
                small(first.live + first.held + both.live + both.held),
                small(second.live + second.held)
            ),
            "= 0",
            held
        )
    );
    let whole = [&first, &second, &both]
        .iter()
        .all(|carried| carried.lacking + carried.reopened == 0);
    println!(
        "{}",
        super::gate(
            "H4",
            "carried: a held part names only rows the store holds, reopened offline too",
            "rows a held part names the store lacks, before the re-runs and reopened offline",
            (1, 1),
            (
                small(first.lacking + first.reopened),
                small(second.lacking + second.reopened)
            ),
            "= 0",
            whole
        )
    );
    let named = [&first, &second, &both]
        .iter()
        .all(|carried| carried.apart == 0);
    println!(
        "{}",
        super::gate(
            "H4",
            "carried: the driver names each page's part as the store holds it",
            "pages whose part the driver and the store name apart, before the re-runs",
            (1, 1),
            (small(first.apart + both.apart), small(second.apart)),
            "= 0",
            named
        )
    );
    Ok(held && whole && named && refused_gate(dir)?)
}

fn refused_gate(dir: &Path) -> Result<bool, String> {
    let (first, second) = (beside(dir, true)?, beside(dir, false)?);
    let line = |beside: &Beside| {
        format!(
            "{} pages whose part the driver and the store name apart, {} answered pages whose record holds no part, the other kept as the store held it {}, landed once re-run {}, {} read whole, {} refusals reported, no re-run after {}",
            beside.apart,
            beside.bare,
            beside.kept,
            beside.landed,
            beside.whole,
            beside.refusals,
            beside.quiet
        )
    };
    println!(
        "carried: the answer taken up first one the store refuses: {}; the second: {}",
        line(&first),
        line(&second)
    );
    let lands = |beside: &Beside| beside.apart + beside.bare == 0 && beside.landed;
    let beside = lands(&first) && lands(&second);
    println!(
        "{}",
        super::gate(
            "H4",
            "carried: a page answered beside one the store refuses is named as the store holds it",
            "pages named apart and answered pages whose record holds no part",
            (1, 1),
            (
                small(first.apart + first.bare),
                small(second.apart + second.bare)
            ),
            "= 0, the other landed once re-run",
            beside
        )
    );
    let ended =
        |beside: &Beside| beside.kept && beside.whole == 1 && beside.refusals == 1 && beside.quiet;
    let innocent = ended(&first) && ended(&second);
    println!(
        "{}",
        super::gate(
            "H4",
            "carried: a refusal reads whole the page refused alone, which fails at its second",
            "pages read whole",
            (1, 1),
            (small(first.whole), small(second.whole)),
            "= 1, the other kept, 1 refusal reported, no re-run after",
            innocent
        )
    );
    let (staged, apart) = replaced(dir)?;
    println!(
        "carried: a write replaced in the queue: {staged} pages left staged, {apart} named apart"
    );
    let replaced = staged + apart == 0;
    println!(
        "{}",
        super::gate(
            "H4",
            "carried: a write replaced before it is applied leaves no page staged",
            "pages left staged, pages named apart once re-run",
            (1, 1),
            (small(staged), small(apart)),
            "= 0",
            replaced
        )
    );
    Ok(beside && innocent && replaced)
}

struct Left {
    held: usize,
    closing: usize,
    stopped: usize,
    commits: u64,
    opens: usize,
    spans: usize,
    fetches: usize,
    blocks: (u64, u64),
}

pub fn scoped(deployment: &mut Deployment, call: u64, scope: RemoteScope) -> Result<(), String> {
    deployment.input(Input::Call {
        call,
        command: Command::Scope(scope),
    });
    deployment.input(Input::Call {
        call: call + 1,
        command: Command::Pull {
            local_progress: false,
        },
    });
    deployment.drain()
}

fn left(dir: &Path, n: usize) -> Result<Left, String> {
    let mut deployment = watching(dir, &format!("left-{n}"), n, None)?;
    let store = Arc::clone(&deployment.store);
    let (before, removed) = (commits(&store)?, deployment.removed);
    scoped(
        &mut deployment,
        3,
        RemoteScope {
            leave: (0..n).map(entry).collect(),
            ..RemoteScope::default()
        },
    )?;
    let commits = commits(&store)? - before;
    let records = store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?;
    let closing = records.iter().filter(|page| page.closing).count();
    let (stopped, leaving) = (deployment.removed - removed, deployment.blocks);
    let (opens, spans, fetches) = (
        deployment.opens,
        deployment.watching.len(),
        deployment.fetches,
    );
    scoped(
        &mut deployment,
        5,
        RemoteScope {
            hold: (0..n).map(entry).collect(),
            ..RemoteScope::default()
        },
    )?;
    Ok(Left {
        held: records.len() - closing,
        closing,
        stopped,
        commits,
        opens: deployment.opens - opens,
        spans: deployment.watching.len() - spans,
        fetches: deployment.fetches - fetches,
        blocks: (leaving, deployment.blocks - leaving),
    })
}

/// The allocations of leaving a page with an end while `m` later pages are orphaned.
fn orphaned(dir: &Path, m: usize) -> Result<u64, String> {
    let mut deployment = watching(dir, &format!("orphaned-{m}"), 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let unfinished =
        Deployment::page(Some(&id), 0, "g", "y").replace(r#""isDone":true"#, r#""isDone":false"#);
    let set = deployment.version.0;
    deployment.transition(set, &[(query, unfinished)]);
    deployment.drain()?;
    let orphans = (0..m)
        .map(|at| {
            let mut orphan = (*entry(1 + at)).clone();
            orphan.cursor = Some(Box::new(remote::RemoteCursor {
                path: "/after".to_owned(),
                boundary: Value::Object(value::Object::new()),
            }));
            Arc::new(orphan)
        })
        .collect();
    scoped(
        &mut deployment,
        3,
        RemoteScope {
            hold: orphans,
            ..RemoteScope::default()
        },
    )?;
    let blocks = deployment.blocks;
    scoped(
        &mut deployment,
        5,
        RemoteScope {
            leave: vec![entry(0)],
            ..RemoteScope::default()
        },
    )?;
    Ok(deployment.blocks - blocks)
}

fn rehold(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let mut deployment = watching(dir, &format!("rehold-{n}"), n, None)?;
    let (query, _) = deployment
        .watching
        .last()
        .cloned()
        .ok_or("no page is watched")?;
    deployment.transition(
        deployment.version.0,
        &[(query, r#"{"split":true}"#.to_owned())],
    );
    deployment.drain()?;
    let asked = deployment.asked;
    scoped(
        &mut deployment,
        3,
        RemoteScope {
            leave: vec![entry(0)],
            ..RemoteScope::default()
        },
    )?;
    scoped(
        &mut deployment,
        5,
        RemoteScope {
            hold: vec![entry(0)],
            ..RemoteScope::default()
        },
    )?;
    deployment.unpark()?;
    let waiting = deployment
        .pending
        .as_ref()
        .map_or_default(|pending| pending.scope);
    Ok((waiting, deployment.asked - asked))
}

fn reasked(dir: &Path, n: usize) -> Result<(u64, usize, bool, usize, usize), String> {
    let mut deployment = watching(dir, &format!("reasked-{n}"), n, None)?;
    let store = Arc::clone(&deployment.store);
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    deployment.refuses.insert(id);
    deployment.lines = vec!["[LOG] 'refusing'".to_owned()];
    let before = commits(&store)?;
    let printed = deployment.printed;
    deployment.transition(
        deployment.version.0,
        &[(query, Deployment::REFUSED.to_owned())],
    );
    deployment.drain()?;
    deployment.lines.clear();
    let wrote = commits(&store)? - before;
    let lines = deployment.printed - printed;
    let reported = deployment.refusals;
    let refused = deployment
        .watching
        .iter()
        .find(|(_, watched)| deployment.refuses.contains(watched))
        .map(|(query, _)| *query)
        .ok_or("the refused page is not watched")?;
    deployment.transition(
        deployment.version.0,
        &[(
            refused,
            r#"{"refused":"other","code":"EMBEDDED_INVALID_ARGUMENT"}"#.to_owned(),
        )],
    );
    deployment.drain()?;
    let reason = deployment.refusals - reported;
    super::driver::queue(&store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    let hosted = super::store::convex_id(900_000);
    deployment.commit(&format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[[{{"table":"notes","rowId":"{hosted}","fields":{{"body":"x"}}}}]],"effects":{{"inserts":[["{hosted}"]],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    ));
    deployment.drain()?;
    let unchanged = deployment
        .watching
        .iter()
        .filter(|(_, id)| !deployment.refuses.contains(id))
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    deployment.transition(deployment.version.0, &unchanged);
    deployment.drain()?;
    let released = !store
        .remote()
        .settled()
        .at("notes", &hosted)
        .map_err(|error| error.to_string())
        .map(|at| at.is_some())?;
    Ok((wrote, lines, released, reported, reason))
}

/// docs/spec/sync/hosted.yaml, Printed
fn reprinted(dir: &Path) -> Result<usize, String> {
    let mut deployment = watching(dir, "reprinted", 1, None)?;
    let store = Arc::clone(&deployment.store);
    let (query, id) = deployment
        .watching
        .last()
        .cloned()
        .ok_or("no page is watched")?;
    deployment.silent = true;
    let changed = Deployment::page(Some(&id), 0, "c", "changed");
    deployment.transition(deployment.version.0, &[(query, changed)]);
    deployment.drain()?;
    let (replaced, _) = deployment
        .watching
        .last()
        .cloned()
        .ok_or("no page is watched")?;
    if replaced == query {
        return Err("the watch was not replaced".to_owned());
    }
    super::driver::queue(&store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    let at = deployment.version.1 + 100;
    deployment.commit_at(
        r#"{"outcome":"none","readyThrough":0,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#,
        at,
    );
    deployment.drain()?;
    let holds = r#"{"holds":true}"#;
    deployment.lines = vec!["[LOG] 'first'".to_owned()];
    deployment.transition(deployment.version.0, &[(replaced, holds.to_owned())]);
    deployment.drain()?;
    let printed = deployment.printed;
    deployment.lines = vec!["[LOG] 'next'".to_owned()];
    deployment.transition(deployment.version.0, &[(replaced, holds.to_owned())]);
    deployment.drain()?;
    Ok(deployment.printed - printed)
}

/// docs/spec/sync/pages.yaml, Owed
fn reopened_refused(dir: &Path, n: usize) -> Result<bool, String> {
    let name = format!("refused-open-{n}");
    let seeded = watching(dir, &name, n, None)?;
    let (store, pages) = seeded.close();
    let (driver, socket) = relaunch(&store, n)?;
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket).holding(pages);
    deployment.refuses.insert("pg0".to_owned());
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    let unchanged = deployment
        .watching
        .iter()
        .filter(|(_, id)| !deployment.refuses.contains(id))
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    deployment.transition(deployment.version.0, &unchanged);
    deployment.drain()?;
    super::driver::queue(&store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    let hosted = super::store::convex_id(900_000);
    deployment.commit(&format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[[{{"table":"notes","rowId":"{hosted}","fields":{{"body":"x"}}}}]],"effects":{{"inserts":[["{hosted}"]],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    ));
    deployment.drain()?;
    deployment.transition(deployment.version.0, &unchanged);
    deployment.drain()?;
    let released = !store
        .remote()
        .settled()
        .at("notes", &hosted)
        .map_err(|error| error.to_string())
        .map(|at| at.is_some())?;
    Ok(released)
}

fn rehold_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let count = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let ((waiting, asked), (waiting_m, asked_m)) = (rehold(dir, n)?, rehold(dir, 10 * n)?);
    let mut held = super::driver::report(
        "left: held again under a re-run, entries waiting",
        "entries waiting once the re-run answers",
        n,
        count(waiting),
        count(waiting_m),
        "= 0",
        waiting == 0 && waiting_m == 0,
    );
    held &= super::driver::report(
        "left: held again under a re-run, watches run",
        "rows watches run since: the query's, the re-run's page naming what it holds",
        n,
        count(asked),
        count(asked_m),
        "= 1",
        asked == 1 && asked_m == 1,
    );
    Ok(held)
}

fn reasked_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let count = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let (small, large) = (reasked(dir, n)?, reasked(dir, 10 * n)?);
    let reopened = (reopened_refused(dir, n)?, reopened_refused(dir, 10 * n)?);
    let next = reprinted(dir)?;
    let mut held = super::driver::report(
        "printed: a watch's next answer under a fence",
        "console lines of the run after its first",
        1,
        count(next),
        count(next),
        "= 1",
        next == 1,
    );
    for (name, unit, at, at_m, holds) in [
        (
            "refused: store commits, the watch held again",
            "commits of one page write: the page, its attempt cleared in it",
            usize::try_from(small.0).unwrap_or(usize::MAX),
            usize::try_from(large.0).unwrap_or(usize::MAX),
            small.0 == 1 && large.0 == 1,
        ),
        (
            "refused: lines printed, the watch held again",
            "console lines of one run",
            small.1,
            large.1,
            small.1 == 1 && large.1 == 1,
        ),
        (
            "refused: an applied write released beside it",
            "writes released",
            usize::from(small.2),
            usize::from(large.2),
            small.2 && large.2,
        ),
        (
            "refused: reports of one reason, the watch held again",
            "refusals reported",
            small.3,
            large.3,
            small.3 == 1 && large.3 == 1,
        ),
        (
            "refused: reports of the handler's next reason",
            "refusals reported",
            small.4,
            large.4,
            small.4 == 1 && large.4 == 1,
        ),
        (
            "refused: a reopened store's page, an applied write released beside it",
            "writes released",
            usize::from(reopened.0),
            usize::from(reopened.1),
            reopened.0 && reopened.1,
        ),
    ] {
        let bound = if holds && at == 2 { "= 2" } else { "= 1" };
        held &= super::driver::report(name, unit, n, count(at), count(at_m), bound, holds);
    }
    Ok(held)
}

fn left_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (left(dir, n)?, left(dir, 10 * n)?);
    let count = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let mut held = true;
    for (name, unit, at, at_m, bound, holds) in [
        (
            "left: pages held",
            "pages the store holds after every client left",
            small.held,
            large.held,
            "= n",
            small.held == n && large.held == 10 * n,
        ),
        (
            "left: records closing",
            "page records marked closing by the leave",
            small.closing,
            large.closing,
            "= 0",
            small.closing == 0 && large.closing == 0,
        ),
        (
            "left: watches stopped",
            "rows watches the leave stopped",
            small.stopped,
            large.stopped,
            "= n",
            small.stopped == n && large.stopped == 10 * n,
        ),
        (
            "left: commits",
            "store commits of the leave",
            usize::try_from(small.commits).unwrap_or(usize::MAX),
            usize::try_from(large.commits).unwrap_or(usize::MAX),
            "= 1",
            small.commits == 1 && large.commits == 1,
        ),
        (
            "left: opens on hold again",
            "pages opened when held again",
            small.opens,
            large.opens,
            "= 0",
            small.opens == 0 && large.opens == 0,
        ),
        (
            "left: watches on hold again",
            "rows watches run when held again",
            small.spans,
            large.spans,
            "= n",
            small.spans == n && large.spans == 10 * n,
        ),
        (
            "left: rows reads on hold again",
            "rows reads of unchanged pages when held again",
            small.fetches,
            large.fetches,
            "= 0",
            small.fetches == 0 && large.fetches == 0,
        ),
    ] {
        held &= super::driver::report(name, unit, n, count(at), count(at_m), bound, holds);
    }
    println!(
        "left: allocations of {n} pages: {} leaving, {} held again; of {}: {} leaving, {} held again",
        small.blocks.0,
        small.blocks.1,
        10 * n,
        large.blocks.0,
        large.blocks.1
    );
    let (alone, crowded) = (orphaned(dir, n)?, orphaned(dir, 10 * n)?);
    held &= super::driver::report(
        "left: leave beside orphans",
        "allocations of one page's leave beside n orphaned later pages",
        n,
        i64::try_from(alone).unwrap_or(i64::MAX),
        i64::try_from(crowded).unwrap_or(i64::MAX),
        "<= 1.2x",
        crowded * 5 <= alone * 6,
    );
    Ok(held)
}

pub fn taken_gate(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, large) = (
        rewatched(dir, n, n, false)?,
        rewatched(dir, 10 * n, 10 * n, false)?,
    );
    let held = super::driver::report(
        "rewatch: every answer taken in its turn",
        "re-runs asked in the turn of one transition",
        n,
        i64::try_from(small.reads).unwrap_or(i64::MAX),
        i64::try_from(large.reads).unwrap_or(i64::MAX),
        "= n",
        small.reads == n && large.reads == 10 * n,
    );
    println!(
        "rewatch: {n} changed of {n} pages: {} allocations, {} bytes, {} commits; of {}: {} allocations, {} bytes, {} commits",
        small.blocks,
        small.allocated,
        small.commits,
        10 * n,
        large.blocks,
        large.allocated,
        large.commits
    );
    Ok(held)
}

/// What the store holds at rest once `n` pages of one row each are held, by keyspace, and in all.
fn held_at_rest(
    dir: &Path,
    n: usize,
) -> Result<(std::collections::BTreeMap<String, [u64; 3]>, u64), String> {
    let (store, _) = watching(dir, &format!("rest-{n}"), n, None)?.close();
    let held = store
        .maintenance()
        .held()
        .map_err(|error| error.to_string())?;
    let total = held.values().map(|[_, key, value]| key + value).sum();
    Ok((held, total))
}

/// S17, S18, P3: the bytes the store holds a held row at rest, by keyspace, each row in a page of
/// its own, so a row pays its page's records too: the row's floor is about 120 B (body, order,
/// id mapping, membership both ways) and its page's about 340 B (the page record, the row's
/// print, the retained result's part and digest, the page's ordinal), so 1.6x is 736 B.
fn rest_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let mut totals = [0; 2];
    for (at, size) in [n, 10 * n].into_iter().enumerate() {
        let (held, total) = held_at_rest(dir, size)?;
        for (keyspace, [entries, key, value]) in &held {
            println!(
                "held at rest, {size} rows: {keyspace}: {entries} entries, {} bytes a row ({key} key bytes, {value} value bytes)",
                (key + value) / size as u64
            );
        }
        totals[at] = total / size as u64;
    }
    Ok(super::driver::report(
        "held row at rest in a page of its own (S17 floor 460 B)",
        "bytes a held row in every keyspace",
        n,
        i64::try_from(totals[0]).unwrap_or(i64::MAX),
        i64::try_from(totals[1]).unwrap_or(i64::MAX),
        "<= 736",
        totals[0] <= 736 && totals[1] <= 736,
    ))
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let mut held = written_gate(dir, n)? & left_gate(dir, n)? & rehold_gate(dir, n)?;
    held &= reasked_gate(dir, n)?;
    held &= untaken_gate(dir)?
        & carried_gate(dir)?
        & piece_gate(dir)?
        & torn_gate(dir)?
        & confirmed_gate(dir, n)?;
    let (left, answered, ordered) = rekeyed(dir)?;
    let distinct = answered
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    println!(
        "{}",
        super::gate(
            "H4",
            "rekeyed: one result per query",
            &format!(
                "result keys left of 10 queries ({} re-runs)",
                answered.len()
            ),
            (10, 10),
            (small(left), small(left)),
            "= 10",
            left == 10
        )
    );
    println!(
        "{}",
        super::gate(
            "H4",
            "rekeyed: each page held once, in order",
            &format!("answers of 7 re-runs ({distinct} distinct)"),
            (7, 7),
            (small(answered.len()), small(answered.len())),
            "= 7",
            answered.len() == 7 && distinct == 7 && ordered
        )
    );
    held &= left == 10 && answered.len() == 7 && distinct == 7 && ordered;
    let (landed, reruns) = repacked(dir)?;
    println!(
        "{}",
        super::gate(
            "H4",
            "repacked: the watch's result lands",
            &format!("results under the moved key ({reruns} re-runs)"),
            (1, 1),
            (u8::from(landed), u8::from(landed)),
            "= 1",
            landed
        )
    );
    held &= landed;
    let left = unread(dir)?;
    println!(
        "{}",
        super::gate(
            "H4",
            "unread: a result nothing reads leaves",
            "results left of 5 keys read (a release, a double rekey, an absent page)",
            (1, 1),
            (small(left), small(left)),
            "= 1",
            left == 1
        )
    );
    held &= left == 1;
    let (small, large) = (relaunched(dir, n)?, relaunched(dir, 10 * n)?);
    held &= super::driver::report(
        "relaunch: one query opened of those held",
        "queries the launch adds",
        n,
        i64::try_from(small).unwrap_or(i64::MAX),
        i64::try_from(large).unwrap_or(i64::MAX),
        "= 1",
        small == 1 && large == 1,
    );
    held &= rewatched_gate(dir, n)?;
    held &= rest_gate(dir, n)?;
    Ok(held)
}

fn confirmed_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let (small, large) = (confirmed(dir, n)?, confirmed(dir, 10 * n)?);
    let held = super::driver::report(
        "confirmed: a session's first confirmation steps its live parts",
        "entries stepped, one part live, reopened",
        n,
        i64::try_from(small.1).unwrap_or(i64::MAX),
        i64::try_from(large.1).unwrap_or(i64::MAX),
        "equal",
        small.1 == large.1,
    );
    println!(
        "confirmed: one live part of {n} retained: {} entries stepped in the store that ended the rest, {} once reopened; of {}: {}, {}",
        small.0,
        small.1,
        10 * n,
        large.0,
        large.1
    );
    Ok(held)
}

/// docs/spec/queries/pagination.yaml, Complete: the entries a session's first confirmation steps,
/// one part live of the `n` the store retains, the confirmation before it having ended the rest:
/// in that store, and once it closed and opened again.
fn confirmed(dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let name = format!("confirmed-{n}");
    let (store, _) = watching(dir, &name, n, None)?.close();
    let live = store
        .remote()
        .held()
        .list()
        .map_err(|error| error.to_string())?
        .into_iter()
        .next()
        .map(|page| [(page.result_key, page.position)])
        .ok_or("no page is held")?;
    let stepped = |store: &EmbeddedStore, epoch: u8| -> Result<u64, String> {
        let before = store.maintenance().steps();
        store
            .result()
            .confirm(([epoch; 16], i64::from(epoch)), &live, &[])
            .map_err(|error| error.to_string())?;
        Ok(store.maintenance().steps() - before)
    };
    stepped(&store, 1)?;
    let open = stepped(&store, 2)?;
    store.close().map_err(|error| error.to_string())?;
    drop(store);
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let inputs = crate::fixture::inputs::Inputs::open(&path).map_err(|error| error.to_string())?;
    let reopened = EmbeddedStore::open(
        &path,
        "",
        "",
        value::Entropy::new(inputs.entropy).read(),
        crate::KEY,
        value::Time::ZERO,
    )
    .map_err(|error| error.to_string())?;
    Ok((open, stepped(&reopened, 3)?))
}

fn held_prints(store: &EmbeddedStore) -> Result<Vec<[u8; 8]>, String> {
    let held = store.remote().held();
    let mut printed = Vec::new();
    for page in held.list().map_err(|error| error.to_string())? {
        if page.result_key == "notes:list:0" {
            let prints = held
                .prints(&page.subscription)
                .map_err(|error| error.to_string())?;
            printed.extend(prints.iter().map(|print| print.print));
        }
    }
    Ok(printed)
}

fn answered(known: &[[u8; 8]], body: &str) -> Result<(String, [u8; 8]), String> {
    let page: serde_json::Value = serde_json::from_str(&Deployment::page(None, 0, "h", body))
        .map_err(|error| error.to_string())?;
    let print = *super::driver::printed(&page)?
        .first()
        .ok_or("the page holds no row")?;
    let read = serde_json::json!({
        "known": { "$bytes": super::driver::base64(&known.concat()) },
        "result": "h0",
    });
    Ok((super::driver::fetched(&page, &read)?, print))
}

fn handover(dir: &Path) -> Result<(bool, bool), String> {
    let mut deployment = watching(dir, "handover", 1, None)?;
    let first = deployment.watch("pg0").ok_or("the page is not watched")?;
    let (_, x) = answered(&[], "x")?;
    deployment.silent = true;
    let parting = deployment.version.0;
    deployment.transition(
        parting,
        &[(first, Deployment::page(Some("pg0"), 0, "h", "a"))],
    );
    let replaced = deployment.sent();
    let (_, a) = answered(&[], "a")?;
    if held_prints(&deployment.store)? != [a] {
        return Err("the first change did not land".to_owned());
    }
    let (changed, b) = answered(&[x], "b")?;
    deployment.transition(parting, &[(first, changed)]);
    deployment.reply(&replaced)?;
    deployment.drain()?;
    let carried = held_prints(&deployment.store)? == [b];
    let second = deployment.watch("pg0").ok_or("the page is not watched")?;
    let (stale, _) = answered(&[a], "a")?;
    deployment.transition(deployment.version.0, &[(second, stale)]);
    deployment.drain()?;
    let kept = held_prints(&deployment.store)? == if carried { [b] } else { [a] };
    Ok((carried, kept))
}

fn deferral(dir: &Path) -> Result<[usize; 4], String> {
    let mut deployment = super::driver::entries(dir, "deferral", 1, None)?;
    deployment.wide = 2;
    deployment.drain()?;
    deployment.moved()?;
    let first = deployment.watch("pg0").ok_or("the page is not watched")?;
    let rows = |count: usize, changed: Option<usize>| -> Result<serde_json::Value, String> {
        serde_json::from_str(&Deployment::wide(0, count, "h", changed))
            .map_err(|error| error.to_string())
    };
    let read = |known: &[[u8; 8]]| {
        serde_json::json!({
            "known": { "$bytes": super::driver::base64(&known.concat()) },
            "result": "h0",
        })
    };
    let opened = super::driver::printed(&rows(2, None)?)?;
    let both = super::driver::printed(&rows(2, Some(0))?)?;
    let shrunk = rows(1, Some(0))?;
    deployment.silent = true;
    let parting = deployment.version.0;
    deployment.transition(
        parting,
        &[(
            first,
            super::driver::fetched(&rows(2, Some(0))?, &read(&opened))?,
        )],
    );
    let replaced = deployment.sent();
    deployment.transition(
        parting,
        &[(first, super::driver::fetched(&shrunk, &read(&opened))?)],
    );
    let before = (deployment.removed, deployment.added);
    deployment.reply(&replaced)?;
    deployment.drain()?;
    let (removed, added) = (deployment.removed - before.0, deployment.added - before.1);
    let second = deployment.watch("pg0").ok_or("the page is not watched")?;
    let before = (deployment.removed, deployment.added);
    deployment.transition(
        deployment.version.0,
        &[(second, super::driver::fetched(&shrunk, &read(&both))?)],
    );
    deployment.drain()?;
    Ok([
        removed,
        added,
        deployment.removed - before.0,
        deployment.added - before.1,
    ])
}

pub fn deferral_gate(dir: &Path) -> Result<bool, String> {
    let [removed, added, gone, swapped] = deferral(dir)?;
    println!(
        "deferral: while the read was unanswered {removed} removed, {added} subscribed; its answer changing nothing removed {gone}, subscribed {swapped}"
    );
    let held = (removed, added, gone, swapped) == (1, 1, 1, 1);
    println!(
        "{}",
        super::gate(
            "H4",
            "deferral: a read is replaced once, after it answers",
            "reads removed and subscribed before the answer, and after one changing nothing",
            (1, 1),
            (small(removed + added), small(gone + swapped)),
            "= 2, 2",
            held
        )
    );
    Ok(held)
}

pub fn handover_gate(dir: &Path) -> Result<bool, String> {
    let (carried, kept) = handover(dir)?;
    println!(
        "handover: the replaced read's answer of the change landed {carried}; an answer naming an older row left the page {}",
        if kept { "as it was" } else { "changed" }
    );
    let held = carried && kept;
    println!(
        "{}",
        super::gate(
            "H4",
            "handover: a replaced watch's answer lands a change, never an older row",
            "changes landed by the replaced read, stale answers landed",
            (1, 0),
            (u8::from(carried), u8::from(!kept)),
            "= 1, 0",
            held
        )
    );
    Ok(held)
}

/// The scope the driver counted owed while the page was held apart from its unanswered watch,
/// and once that watch's split was taken up and its re-run landed the rows the watch names.
fn settled(dir: &Path) -> Result<(usize, usize, bool), String> {
    let mut deployment = watching(dir, "settled", 1, None)?;
    let first = deployment.watch("pg0").ok_or("the page is not watched")?;
    let (_, x) = answered(&[], "x")?;
    deployment.silent = true;
    let parting = deployment.version.0;
    deployment.transition(
        parting,
        &[(first, Deployment::page(Some("pg0"), 0, "h", "a"))],
    );
    let replaced = deployment.sent();
    let (_, a) = answered(&[], "a")?;
    let (changed, b) = answered(&[x], "b")?;
    deployment.transition(parting, &[(first, changed)]);
    deployment.reply(&replaced)?;
    deployment.drain()?;
    if held_prints(&deployment.store)? != [b] {
        return Err("the replaced read's answer did not land".to_owned());
    }
    let apart = deployment
        .pending
        .as_ref()
        .map_or_default(|pending| pending.scope);
    let second = deployment.watch("pg0").ok_or("the page is not watched")?;
    deployment.rerunning = true;
    deployment.serving = true;
    deployment.keep(0, &Deployment::page(None, 0, "h", "a"));
    deployment.transition(
        deployment.version.0,
        &[(second, r#"{"split":true}"#.to_owned())],
    );
    deployment.drain()?;
    let owed = deployment
        .pending
        .as_ref()
        .map_or_default(|pending| pending.scope);
    Ok((apart, owed, held_prints(&deployment.store)? == [a]))
}

pub fn settled_gate(dir: &Path) -> Result<bool, String> {
    let (apart, owed, landed) = settled(dir)?;
    println!(
        "settled: scope owed {apart} while the page was held apart from its unanswered watch, {owed} once its split's re-run landed the rows it names (landed {landed})"
    );
    let held = apart == 1 && owed == 0 && landed;
    println!(
        "{}",
        super::gate(
            "H4",
            "settled: a page owes nothing once its watch's answer is taken up",
            "scope owed while held apart, after the answer and its re-run",
            (1, 0),
            (small(apart), small(owed)),
            "= 1, 0",
            held
        )
    );
    Ok(held)
}

fn small(count: usize) -> u8 {
    u8::try_from(count).unwrap_or(u8::MAX)
}

/// A field first written while its row's page is held: with the page's watch answered, and with
/// its watch on the wire, unanswered, when the write lands. Returns the `rows` reads that named
/// the field once the write landed.
fn written_live(dir: &Path, n: usize, inflight: bool) -> Result<usize, String> {
    let name = format!("written-{n}-{inflight}");
    let mut deployment = super::driver::watching_rich(dir, &name, n)?;
    deployment.feeds.clear();
    if inflight {
        let query = deployment.watch("pg0").ok_or("the page is not watched")?;
        deployment.silent = true;
        let query_set = deployment.version.0;
        deployment.transition(
            query_set,
            &[(query, deployment.bodied(Some("pg0"), 0, "c", "changed"))],
        );
        deployment.drain()?;
    }
    deployment
        .store
        .fields()
        .grant_all(&[(
            "notes".to_owned(),
            "r0".to_owned(),
            "body".to_owned(),
            "00112233445566778899aabbccddeeff".to_owned(),
            0,
        )])
        .map_err(|error| error.to_string())?;
    super::lacked::logged(&deployment.store, "m1", "r0", "x")?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if inflight {
        deployment.silent = false;
        let query = deployment.watch("pg0").ok_or("the page is not watched")?;
        let query_set = deployment.version.0;
        deployment.transition(
            query_set,
            &[(
                query,
                r#"{"pageId":"pg0","removed":[],"changes":[],"files":[]}"#.to_owned(),
            )],
        );
        deployment.drain()?;
    }
    Ok(deployment.feeds.len())
}

fn written_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    for (inflight, name) in [
        (
            false,
            "written: a field first written beside its page's answered watch",
        ),
        (
            true,
            "written: a field first written while its page's watch is on the wire",
        ),
    ] {
        let (small, large) = (
            written_live(dir, n, inflight)?,
            written_live(dir, 10 * n, inflight)?,
        );
        held &= super::driver::report(
            name,
            "rows reads naming the field",
            n,
            i64::try_from(small).unwrap_or(i64::MAX),
            i64::try_from(large).unwrap_or(i64::MAX),
            ">= 1",
            small >= 1 && large >= 1,
        );
    }
    Ok(held)
}

fn rewatched_gate(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    for (changed, followed, name) in [
        (0, false, "rewatch: unchanged"),
        (1, false, "rewatch: one changed"),
        (1, true, "rewatch: one changed, a field followed"),
    ] {
        let (small, large) = (
            rewatched(dir, n, changed, followed)?,
            rewatched(dir, 10 * n, changed, followed)?,
        );
        if followed {
            held &= super::driver::report(
                &format!("{name}: re-runs asked"),
                "re-runs asked in the turn of one transition",
                n,
                i64::try_from(small.reads).unwrap_or(i64::MAX),
                i64::try_from(large.reads).unwrap_or(i64::MAX),
                "= 1",
                small.reads == 1 && large.reads == 1,
            );
        }
        held &= super::driver::report(
            name,
            "commits",
            n,
            i64::try_from(small.commits).unwrap_or(i64::MAX),
            i64::try_from(large.commits).unwrap_or(i64::MAX),
            "equal",
            small.commits == large.commits,
        );
        println!(
            "rewatch: {changed} changed of {n} pages: {} allocations, {} bytes, {} bytes written; of {}: {} allocations, {} bytes, {} bytes written",
            small.blocks,
            small.allocated,
            small.written,
            10 * n,
            large.blocks,
            large.allocated,
            large.written
        );
    }
    Ok(held)
}
