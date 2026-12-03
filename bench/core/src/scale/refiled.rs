//! `refiled <pack> <socket> [dir]`: the `stored` product check's held page stage
//! (`packages/embedded/bench/stored.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! A device watching a paper's outline, its page of blocks and the paper itself splits a block
//! the deployment's replay refuses, one it leaves unwritten, one the deployment appended that the
//! device holds no row of, which the deployment runs for it (docs/spec/mutations/online.yaml,
//! Unheld), and `AFTER` more, each after the last one's block refiled, left or landed, the
//! deployment's scheduled jobs run inline or after each answer: every block a split created on
//! the device leaves the outline by the id the device minted once its push is answered
//! (docs/spec/fields/lineage.yaml, Respelled; docs/spec/storage/ids.md, Settled), the forwarded
//! split's block is named by the deployment's id, which resolves the call once the device reads
//! it (docs/spec/sync/hosted.yaml, Resolved), and the outline and the page end holding the
//! deployment's blocks. As the check splits again the moment the outline shows the last split
//! settled, the eager cases run the next split then, the core's other frames still unanswered,
//! answered one at a time or together (`Socket::batched`); the early cases hand each mutation's
//! transition before its response, as Convex's sync worker does when a query its commit
//! invalidated reran first; the framed cases hand each frame the deployment answered in a run of
//! its own, as a socket's messages arrive apart, so the next split can run between a push's answer
//! and the transition that releases its rows. The rewritten cases split the block the refused and
//! the unwritten splits rewrote, with no unheld block between, as the check does: the device runs
//! every one of them itself, the unwritten split's record leaving its fields' view only with the
//! rows it wrote (docs/spec/fields/log.yaml, Prepared), never a row half its write: every page the
//! core publishes shows each block's `stamp` and its children's alike. The refiled cases split, with
//! the unwritten gate, the block the last split created once it refiled, so a record answered
//! retracted waits on the release under the block's hosted id. The reopened cases close the core
//! once the unwritten split's push is answered, before its transition, the cut case killing it as
//! that answer settles, before its call's end (`remote::CUT`), so the reopened store holds each of
//! its records answered retracted exactly as a close leaves them (docs/spec/fields/log.yaml,
//! Prepared), the failed case failing that answer's commit once (`remote::FAIL`), which settles it
//! again as if it never ran, the refused case failing the refused split's answer's commit once its
//! refused records' fields flushed and their `rejected` revisions were written (`storage::FAIL`),
//! which settles it again keeping every revision the case that never fails keeps
//! (docs/spec/storage/durability.md, Cached), the failed case also failing the commit of the first
//! later transition that leaves a held field unnamed, carrying that field besides, its chunk read
//! refused and its page answer naming another value (`remote::REFUSE`), whose rollback leaves the
//! field's holding as it stood and whose page pairs and read answers the next transition takes up
//! again (`remote::STUCK`), and the relaunched cases
//! before it is sent, its answer landing before the app subscribes again, then split again before
//! it does: either way the record leaves its view only with its rows. A block still named, or a
//! forwarded one never named, once the core and the deployment quiet waits on an event that never
//! comes. Every case fails, once, the gate's read after the first committed transition that
//! answered anything (`remote::TOLD`): what each committed transition settled, showed and kept
//! reaches a tick all the same (`remote::TAKEN`, docs/spec/storage/durability.md, Cached).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Minted, Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const AFTER: u32 = 20;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn ids(answer: &Value) -> Vec<String> {
    let Value::Array(items) = answer else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match item {
            Value::String(id) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

fn shown(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .shown(watch)
        .and_then(|bytes| Value::decode(bytes).ok())
}

/// Each block the page last published shows with its `stamp` apart from its children's, which
/// every write of the bench application's sets alike (`rewritten`).
fn tear(driven: &Driven, write: &str, torn: &mut Vec<String>) {
    let Some(Value::Object(page)) = shown(driven, 2) else {
        return;
    };
    let Some(Value::Array(items)) = page.get("page") else {
        return;
    };
    for item in items {
        let Value::Object(block) = item else {
            continue;
        };
        let stamp = block.get("stamp");
        let children = match block.get("children") {
            Some(Value::Object(children)) => children.get("stamp"),
            _ => None,
        };
        if stamp != children && torn.len() < 8 {
            torn.push(format!(
                "{write}: {:?} stamp {stamp:?} children {children:?}",
                block.get("_id")
            ));
        }
    }
}

#[derive(Default)]
struct Refiled {
    /// Each split whose block the outline still named by the id the device minted once its push
    /// was answered, or did not name by the deployment's id once its forward was: its write and the
    /// outline.
    unrefiled: Vec<(String, Vec<String>)>,
    /// Each split the device's own run threw, as a client's promise rejects.
    thrown: Vec<(String, String)>,
    /// Each split the deployment ran for the device, answering its own id
    /// (docs/spec/mutations/online.yaml, Deployment).
    forwarded: Vec<String>,
    outline: usize,
    page: usize,
    deployed: usize,
    failures: Vec<String>,
    /// Each block a published page showed with its `stamp` apart from its children's, a row half
    /// the device's write and half the deployment's answer: the write being split, the block and
    /// both stamps.
    torn: Vec<String>,
    /// Whether the gate's read after the first committed transition that answered anything failed
    /// transiently ([`remote::TOLD`]), each case's once.
    told: bool,
    /// The revisions the store kept, and the held records its fields hold, once the core closed.
    kept: u64,
    records: u64,
}

impl Refiled {
    fn pass(&self, forced: bool) -> bool {
        let forwarded: &[&str] = if forced { &["forwarded"] } else { &[] };
        let blocks = AFTER as usize + 1 + 2 * usize::from(forced);
        self.unrefiled.is_empty()
            && self.torn.is_empty()
            && self.thrown.is_empty()
            && self.failures.is_empty()
            && self.forwarded == forwarded
            && [self.outline, self.page, self.deployed]
                .iter()
                .all(|shown| *shown == blocks)
    }
}

/// The paper the deployment creates, its control rows gating the first two splits, and its one
/// block: the paper's id and the block's.
fn papered(socket: &mut Socket) -> Result<(String, String), String> {
    let paper = socket.write("papers:create", &serde_json::json!({ "run": "r:refiled" }))?;
    let paper = paper
        .as_str()
        .ok_or_else(|| format!("papers:create answered {paper}"))?
        .to_owned();
    let control = format!("{paper}:ctl");
    socket.write(
        "watch:seed",
        &serde_json::json!({ "run": control, "count": 2, "bytes": 16 }),
    )?;
    socket.write(
        "watch:bump",
        &serde_json::json!({ "run": control, "n": 0, "body": "refuse" }),
    )?;
    socket.write(
        "watch:bump",
        &serde_json::json!({ "run": control, "n": 1, "body": "skip" }),
    )?;
    let first = socket.write(
        "papers:seed",
        &serde_json::json!({ "paper": paper, "texts": ["ab"] }),
    )?;
    let first = first[0]
        .as_str()
        .ok_or_else(|| format!("papers:seed answered {first}"))?
        .to_owned();
    socket.write(
        "papers:order",
        &serde_json::json!({ "paper": paper, "ids": [first] }),
    )?;
    Ok((paper, first))
}

/// The device's watches of the paper's outline, its page of blocks and the paper itself.
fn watched(driven: &mut Driven, paper: &str) -> Result<(), String> {
    let args = object(&[("paper", Value::String(paper.to_owned()))]);
    let mut paging = Object::new();
    paging.insert("numItems", Value::Float64(f64::from(4 * AFTER)));
    paging.insert("cursor", Value::Null);
    let paged = object(&[
        ("paper", Value::String(paper.to_owned())),
        ("paginationOpts", Value::Object(paging)),
    ]);
    driven.published = Some(Vec::new());
    driven.drive(vec![
        CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "papers:outline", &args),
            hosted: true,
        },
        CoreInput::Watch {
            watch: 2,
            provider: 0,
            request: request(CallKind::Query, "papers:page", &paged),
            hosted: true,
        },
        CoreInput::Watch {
            watch: 3,
            provider: 0,
            request: request(CallKind::Query, "papers:get", &args),
            hosted: true,
        },
    ])
}

/// How the gate answers the core after each split.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Answered {
    /// Every frame until the core and the deployment quiet, before the gate looks.
    Quiet,
    /// One socket or frame at a time, only until the outline drops the split's block.
    Stepped,
    /// Every frame the core sent at once (`Socket::batched`), only until the outline drops it.
    Batched,
    /// One frame the deployment answered at a time (`Socket::framed`), each in a run of its own,
    /// only until the outline drops it.
    Framed,
}

/// When the core closes and reopens over its store around the unwritten split, as a relaunch does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reopen {
    Never,
    /// Once its push is answered and before the transition after it.
    Answered,
    /// Once it ran and before its push is sent: the push is answered before the app watches
    /// anything again, and the next split runs before it does.
    Unsent,
    /// Killed as its push's answer settles, once its records settled and before the call's own
    /// end ([`remote::CUT`]): a store reopened from what that turn committed.
    Cut,
    /// Never reopened, its push's answer settling first in a commit that fails transiently once
    /// its held records' verdicts ran ([`remote::FAIL`]), rolled back and settled again.
    Failed,
    /// Never reopened, the refused split's answer settling first in a commit that fails
    /// transiently once its refused records' fields flushed and their `rejected` revisions were
    /// written ([`storage::FAIL`]), rolled back, the held fields with it, and settled again: its
    /// store keeps every revision and holds every held record the case that never fails does
    /// (docs/spec/storage/durability.md, Cached).
    Refused,
}

/// A run of the stage: the deployment's scheduler held until a release or not, each mutation's
/// transition handed before its response or after, how the core is answered, and whether a split
/// of an unheld block comes between the unwritten split and the rest, or the rest split the block
/// the refused and the unwritten splits rewrote, as the check does.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a case is a row of independent switches, as `CASES` lists them"
)]
struct Case {
    name: &'static str,
    scheduled: bool,
    early: bool,
    answered: Answered,
    forced: bool,
    reopen: Reopen,
    /// Whether the first later split is followed by one of the block it created under the
    /// unwritten split's gate, once that block refiled.
    refiled: bool,
}

/// Whether the outline shows the split that answered `created` settled: a block the device minted
/// gone from it, and one the deployment ran the split for named in it, its fold following the
/// call's answer (docs/spec/sync/hosted.yaml, Resolved; docs/spec/fields/sequencer.yaml, Lag).
fn landed(driven: &Driven, created: &str) -> bool {
    let named = shown(driven, 1).is_some_and(|value| ids(&value).iter().any(|id| id == created));
    named == Minted::decode(created).is_none()
}

/// Answers the core as `case` does until its outline shows the split that answered `created`
/// settled (`landed`), as the check's next split runs once it does, a held scheduler's jobs run
/// only once nothing else is asked: whether it did not once the core and the deployment quieted.
fn eager(
    socket: &mut Socket,
    driven: &mut Driven,
    (write, created): (&str, &str),
    case: &Case,
    torn: &mut Vec<String>,
) -> Result<bool, String> {
    loop {
        if landed(driven, created) {
            return Ok(false);
        }
        let answered = match case.answered {
            Answered::Batched => socket.batched(driven)?,
            Answered::Framed => socket.framed(driven)?,
            Answered::Quiet | Answered::Stepped => socket.step(driven)?,
        };
        tear(driven, write, torn);
        if answered {
            continue;
        }
        if !case.scheduled || !socket.freed(driven)? {
            return Ok(true);
        }
    }
}

/// Calls `papers:split` of the block `id` under the control row `gate`: the call.
fn split(driven: &mut Driven, id: &str, gate: u32) -> Result<u32, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "papers:split",
            &object(&[
                ("id", Value::String(id.to_owned())),
                ("at", Value::Float64(1.0)),
                ("base", Value::String("ab".to_owned())),
                ("gate", Value::Float64(f64::from(gate))),
            ]),
        ),
    }])?;
    Ok(call)
}

/// Answers the core as `case` does until the call `call` settles, as the check awaits each split:
/// one the deployment runs for the device settles only once its answer comes back. The failed
/// case fails the commit of the unwritten split's answer once ([`remote::FAIL`]).
fn resolved(
    socket: &mut Socket,
    driven: &mut Driven,
    (write, call): (&str, u32),
    case: &Case,
    torn: &mut Vec<String>,
) -> Result<Option<CoreAnswer>, String> {
    if case.reopen == Reopen::Failed && write == "unwritten" {
        remote::FAIL.store(true, std::sync::atomic::Ordering::Relaxed);
        remote::REFUSE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if case.reopen == Reopen::Refused && write == "refused" {
        storage::FAIL.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    loop {
        if let Some(answer) = driven.settled(call) {
            return Ok(Some(answer));
        }
        let answered = match case.answered {
            Answered::Batched => socket.batched(driven)?,
            Answered::Framed => socket.framed(driven)?,
            Answered::Quiet | Answered::Stepped => socket.step(driven)?,
        };
        tear(driven, write, torn);
        if answered {
            continue;
        }
        if !case.scheduled || !socket.freed(driven)? {
            return Ok(driven.settled(call));
        }
    }
}

/// Arms one transient failure of the gate's read after a committed transition that answered
/// anything ([`remote::TOLD`]), counting what committed transitions answer afresh
/// ([`remote::TAKEN`]).
fn armed() {
    for taken in &remote::TAKEN {
        taken.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    remote::TOLD.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn refiled(pack: &str, program: &str, dir: &Path, case: &Case) -> Result<Refiled, String> {
    let scheduled = case.scheduled;
    let eagerly = case.answered != Answered::Quiet;
    let mut socket = Socket::open(program)?;
    socket.early = case.early;
    let (paper, first) = papered(&mut socket)?;
    let mut driven = Driven::opened(pack, &dir.join(case.name), true, &|_| Ok(()))?;
    driven.heard = Some(Vec::new());
    let ran = (|| -> Result<Refiled, String> {
        socket.answer(&mut driven)?;
        watched(&mut driven, &paper)?;
        socket.answer(&mut driven)?;
        if scheduled {
            socket.hold()?;
        }
        let mut out = Refiled::default();
        let mut last = first;
        let forwarded = case.forced.then_some(("forwarded", 2));
        let refiled = case.refiled.then_some(("refiled", 1));
        let writes = [("refused", 0), ("unwritten", 1)]
            .into_iter()
            .chain(forwarded)
            .chain([("after", 2)])
            .chain(refiled)
            .chain(std::iter::repeat_n(("after", 2), AFTER as usize - 1));
        let mut unwatched = false;
        for (write, gate) in writes {
            if write == "forwarded" {
                last = unheld(&mut socket, &paper)?;
            }
            let call = split(&mut driven, &last, gate)?;
            if case.reopen == Reopen::Unsent && write == "unwritten" {
                relaunch(&mut socket, &mut driven)?;
                unwatched = true;
                continue;
            }
            if !eagerly {
                socket.answer(&mut driven)?;
                if scheduled {
                    socket.release(&mut driven)?;
                }
            }
            let answer = resolved(&mut socket, &mut driven, (write, call), case, &mut out.torn)?;
            if std::mem::take(&mut unwatched) {
                rewatch(&mut socket, &mut driven, &paper, &mut out.torn)?;
            }
            if matches!(case.reopen, Reopen::Answered | Reopen::Cut) && write == "unwritten" {
                remote::CUT.store(
                    case.reopen == Reopen::Cut,
                    std::sync::atomic::Ordering::Relaxed,
                );
                reopen(&mut socket, &mut driven, &paper, answer.as_ref(), &mut out)?;
            }
            let created = match answer {
                Some(CoreAnswer::Returned { value }) => match Value::decode(&value) {
                    Ok(Value::String(created)) => created,
                    _ => continue,
                },
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                    out.thrown.push((write.to_owned(), failure.message));
                    continue;
                }
                _ => {
                    out.thrown.push((write.to_owned(), "unsettled".to_owned()));
                    continue;
                }
            };
            if Minted::decode(&created).is_none() {
                out.forwarded.push(write.to_owned());
            }
            let unsettled = if eagerly {
                eager(
                    &mut socket,
                    &mut driven,
                    (write, &created),
                    case,
                    &mut out.torn,
                )?
            } else {
                !landed(&driven, &created)
            };
            if unsettled {
                let outline = shown(&driven, 1).map_or_default(|value| ids(&value));
                out.unrefiled.push((write.to_owned(), outline));
            }
            if gate == 2 {
                last = created;
            }
        }
        if eagerly {
            socket.answer(&mut driven)?;
            if scheduled {
                socket.release(&mut driven)?;
            }
        }
        ended(&mut socket, &mut driven, &paper, &mut out)?;
        Ok(out)
    })();
    socket.close();
    drop(driven);
    ran
}

/// The revisions the store at `path` keeps, and the held records its fields hold, as a reopen
/// reads them.
fn stored(pack: &str, path: &Path) -> Result<(u64, u64), String> {
    let failed = |error: storage::StorageError| error.to_string();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = storage::EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        super::device::now(1),
    )
    .map_err(failed)?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    store.migration().prepare(&schema).map_err(failed)?;
    let kept = store.doc().count().read("__e_revisions").map_err(failed)?;
    let (records, _) = store
        .fields()
        .held(&[], |holds| {
            Ok(holds
                .fields
                .values()
                .map(|field| field.recorded().count())
                .sum::<usize>())
        })
        .map_err(failed)?;
    Ok((
        u64::try_from(kept).unwrap_or(0),
        u64::try_from(records).unwrap_or(0),
    ))
}

/// What the core and the deployment hold once the stage quieted: the outline, the page and the
/// deployment's outline, and every failure the core stated.
fn ended(
    socket: &mut Socket,
    driven: &mut Driven,
    paper: &str,
    out: &mut Refiled,
) -> Result<(), String> {
    tear(driven, "end", &mut out.torn);
    if remote::FAIL.swap(false, std::sync::atomic::Ordering::Relaxed) {
        out.failures
            .push("no answer of a push carrying held records settled".to_owned());
    }
    if storage::FAIL.swap(false, std::sync::atomic::Ordering::Relaxed) {
        out.failures
            .push("no held pass kept a refused record".to_owned());
    }
    let taken = remote::TAKEN
        .each_ref()
        .map(|taken| taken.swap(0, std::sync::atomic::Ordering::Relaxed));
    if taken[0] != taken[1] {
        out.failures.push(format!(
            "committed transitions answered {} settled records, commits and kept revisions, ticks {}",
            taken[0], taken[1]
        ));
    }
    out.told = !remote::TOLD.swap(false, std::sync::atomic::Ordering::Relaxed);
    if remote::REFUSE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        out.failures
            .push("no transition left a held field unnamed".to_owned());
    }
    for (stuck, moved) in remote::STUCK.iter().zip(["refusal flag", "page value"]) {
        let stuck = stuck.swap(0, std::sync::atomic::Ordering::Relaxed);
        if stuck > 0 {
            out.failures.push(format!(
                "{stuck} failed transitions left an unnamed field's {moved} moved"
            ));
        }
    }
    let untaken = remote::STUCK[2].swap(0, std::sync::atomic::Ordering::Relaxed);
    if untaken > 0 {
        out.failures.push(format!(
            "{untaken} page pairs and read answers a failed transition took up were not taken up again"
        ));
    }
    out.outline = shown(driven, 1).map_or_default(|value| ids(&value).len());
    out.page = match shown(driven, 2) {
        Some(Value::Object(page)) => match page.get("page") {
            Some(Value::Array(items)) => items.len(),
            _ => 0,
        },
        _ => 0,
    };
    out.deployed = deployed(socket, paper)?;
    let heard = driven.heard.take().into_iter().flatten();
    out.failures.extend(heard.filter_map(|effect| match effect {
        CoreEffect::Status { status } => status.failure.map(|failure| failure.message),
        _ => None,
    }));
    Ok(())
}

/// Whether the device's own run of a split throws when it runs between the answer and the
/// transition of its keystroke into a block another client typed into first, which the device had
/// not read, so the deployment's replay of the keystroke diverges from the device's: `ran`, the
/// answer the deployment gave for a forwarded split, or the failure its run threw.
fn corrected(pack: &str, program: &str, dir: &Path) -> Result<String, String> {
    let mut socket = Socket::open(program)?;
    let (paper, first) = papered(&mut socket)?;
    let mut driven = Driven::opened(pack, &dir.join("corrected"), true, &|_| Ok(()))?;
    let ran = (|| -> Result<String, String> {
        socket.answer(&mut driven)?;
        watched(&mut driven, &paper)?;
        socket.answer(&mut driven)?;
        socket.write(
            "papers:type",
            &serde_json::json!({ "id": first, "text": "abc", "base": "ab" }),
        )?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "papers:type",
                &object(&[
                    ("id", Value::String(first.clone())),
                    ("text", Value::String("Xab".to_owned())),
                    ("base", Value::String("ab".to_owned())),
                ]),
            ),
        }])?;
        if !socket.framed_answer(&mut driven)? {
            return Err("the keystroke's push was never answered".to_owned());
        }
        let call = split(&mut driven, &first, 2)?;
        let case = Case {
            name: "corrected",
            scheduled: false,
            early: false,
            answered: Answered::Framed,
            forced: false,
            reopen: Reopen::Never,
            refiled: false,
        };
        let mut torn = Vec::new();
        Ok(
            match resolved(
                &mut socket,
                &mut driven,
                ("corrected", call),
                &case,
                &mut torn,
            )? {
                Some(CoreAnswer::Returned { value }) => match Value::decode(&value) {
                    Ok(Value::String(created)) if Minted::decode(&created).is_some() => {
                        "ran".to_owned()
                    }
                    Ok(other) => format!("forwarded {other:?}"),
                    Err(error) => error.to_string(),
                },
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                    failure.message
                }
                _ => "unsettled".to_owned(),
            },
        )
    })();
    socket.close();
    drop(driven);
    ran
}

/// Closes and reopens the core once the unwritten split's push is answered, before the
/// transition after it, and watches the paper again: a failure where the split's block, `answer`,
/// already left the outline, so the reopen came after its rows were released.
fn reopen(
    socket: &mut Socket,
    driven: &mut Driven,
    paper: &str,
    answer: Option<&CoreAnswer>,
    out: &mut Refiled,
) -> Result<(), String> {
    if !socket.framed_answer(driven)? {
        return Err("the unwritten split's push was never answered".to_owned());
    }
    if remote::CUT.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return Err("the unwritten split's answer settled no held record".to_owned());
    }
    let minted = match answer {
        Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
        _ => None,
    };
    if let Some(Value::String(minted)) = minted
        && landed(driven, &minted)
    {
        out.failures
            .push("the unwritten split's block left before the reopen".to_owned());
    }
    socket.drop_queued();
    driven.reopen()?;
    let (answered, retracted) = driven
        .core
        .held_answered()
        .map_err(|error| error.to_string())?;
    if retracted < answered {
        out.failures.push(format!(
            "of the unwritten split's {answered} records answered retracted, {retracted} reopened so"
        ));
    }
    driven.heard = Some(Vec::new());
    online(driven, socket)?;
    watched(driven, paper)?;
    while socket.framed(driven)? {
        tear(driven, "reopened", &mut out.torn);
    }
    Ok(())
}

/// Closes and reopens the core once the unwritten split ran and before its push is sent, and
/// brings it online watching nothing, so its push is answered before the app subscribes again.
fn relaunch(socket: &mut Socket, driven: &mut Driven) -> Result<(), String> {
    socket.drop_queued();
    driven.reopen()?;
    driven.heard = Some(Vec::new());
    online(driven, socket)
}

/// Watches the paper again after a relaunch, one frame at a time, each page checked whole.
fn rewatch(
    socket: &mut Socket,
    driven: &mut Driven,
    paper: &str,
    torn: &mut Vec<String>,
) -> Result<(), String> {
    watched(driven, paper)?;
    while socket.framed(driven)? {
        tear(driven, "rewatched", torn);
    }
    Ok(())
}

/// Brings a reopened core online: its driver starts on the reconnect backoff
/// (docs/spec/sync/replication.yaml, Terminal), so its wake, past the longest backoff, connects it.
fn online(driven: &mut Driven, socket: &mut Socket) -> Result<(), String> {
    driven.drive(vec![CoreInput::Network { online: true }])?;
    socket.answer(driven)?;
    for _ in 0..2 {
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        socket.answer(driven)?;
    }
    Ok(())
}

/// A block the deployment appends to the paper's body, which the device holds no row of until a
/// page delivers it: a split of it runs nothing on the device, and the deployment decides it
/// (docs/spec/mutations/online.yaml, Unheld).
fn unheld(socket: &mut Socket, paper: &str) -> Result<String, String> {
    let seeded = socket.write(
        "papers:seed",
        &serde_json::json!({ "paper": paper, "texts": ["ab"] }),
    )?;
    let block = seeded[0]
        .as_str()
        .ok_or_else(|| format!("papers:seed answered {seeded}"))?
        .to_owned();
    socket.write(
        "papers:order",
        &serde_json::json!({ "paper": paper, "ids": [block] }),
    )?;
    Ok(block)
}

fn deployed(socket: &mut Socket, paper: &str) -> Result<usize, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "papers:outline", "args": [{ "paper": paper }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    transition["modifications"][0]["value"]
        .as_array()
        .map(Vec::len)
        .ok_or_else(|| format!("papers:outline answered {transition}"))
}

/// Each case: its name, whether the scheduler is held, whether transitions come early, how the
/// core is answered, whether an unheld block's split comes between, when the core reopens around
/// the unwritten split, and whether a refiled block's split under its gate follows the first later
/// split.
const CASES: [(&str, bool, bool, Answered, bool, Reopen, bool); 32] = [
    (
        "inline",
        false,
        false,
        Answered::Quiet,
        true,
        Reopen::Never,
        false,
    ),
    (
        "scheduled",
        true,
        false,
        Answered::Quiet,
        true,
        Reopen::Never,
        false,
    ),
    (
        "eager",
        false,
        false,
        Answered::Stepped,
        true,
        Reopen::Never,
        false,
    ),
    (
        "eager scheduled",
        true,
        false,
        Answered::Stepped,
        true,
        Reopen::Never,
        false,
    ),
    (
        "early",
        false,
        true,
        Answered::Quiet,
        true,
        Reopen::Never,
        false,
    ),
    (
        "eager early",
        false,
        true,
        Answered::Stepped,
        true,
        Reopen::Never,
        false,
    ),
    (
        "eager coalesced",
        false,
        false,
        Answered::Batched,
        true,
        Reopen::Never,
        false,
    ),
    (
        "eager coalesced scheduled",
        true,
        false,
        Answered::Batched,
        true,
        Reopen::Never,
        false,
    ),
    (
        "rewritten",
        false,
        false,
        Answered::Quiet,
        false,
        Reopen::Never,
        false,
    ),
    (
        "scheduled rewritten",
        true,
        false,
        Answered::Quiet,
        false,
        Reopen::Never,
        false,
    ),
    (
        "eager rewritten",
        false,
        false,
        Answered::Stepped,
        false,
        Reopen::Never,
        false,
    ),
    (
        "eager scheduled rewritten",
        true,
        false,
        Answered::Stepped,
        false,
        Reopen::Never,
        false,
    ),
    (
        "early rewritten",
        false,
        true,
        Answered::Quiet,
        false,
        Reopen::Never,
        false,
    ),
    (
        "eager early rewritten",
        false,
        true,
        Answered::Stepped,
        false,
        Reopen::Never,
        false,
    ),
    (
        "eager coalesced rewritten",
        false,
        false,
        Answered::Batched,
        false,
        Reopen::Never,
        false,
    ),
    (
        "eager coalesced scheduled rewritten",
        true,
        false,
        Answered::Batched,
        false,
        Reopen::Never,
        false,
    ),
    (
        "framed",
        false,
        false,
        Answered::Framed,
        true,
        Reopen::Never,
        false,
    ),
    (
        "framed scheduled",
        true,
        false,
        Answered::Framed,
        true,
        Reopen::Never,
        false,
    ),
    (
        "framed early",
        false,
        true,
        Answered::Framed,
        true,
        Reopen::Never,
        false,
    ),
    (
        "framed rewritten",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Never,
        false,
    ),
    (
        "framed scheduled rewritten",
        true,
        false,
        Answered::Framed,
        false,
        Reopen::Never,
        false,
    ),
    (
        "framed early rewritten",
        false,
        true,
        Answered::Framed,
        false,
        Reopen::Never,
        false,
    ),
    (
        "framed rewritten reopened",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Answered,
        false,
    ),
    (
        "framed scheduled rewritten reopened",
        true,
        false,
        Answered::Framed,
        false,
        Reopen::Answered,
        false,
    ),
    (
        "eager rewritten reopened",
        false,
        false,
        Answered::Stepped,
        false,
        Reopen::Answered,
        false,
    ),
    (
        "framed rewritten cut",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Cut,
        false,
    ),
    (
        "framed rewritten failed",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Failed,
        false,
    ),
    (
        "framed rewritten refused",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Refused,
        false,
    ),
    (
        "rewritten relaunched",
        false,
        false,
        Answered::Quiet,
        false,
        Reopen::Unsent,
        false,
    ),
    (
        "framed rewritten relaunched",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Unsent,
        false,
    ),
    (
        "framed rewritten refiled",
        false,
        false,
        Answered::Framed,
        false,
        Reopen::Never,
        true,
    ),
    (
        "eager coalesced rewritten refiled",
        false,
        false,
        Answered::Batched,
        false,
        Reopen::Never,
        true,
    ),
];

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale refiled <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/refiled"),
        std::path::PathBuf::from,
    );
    let mut red = Vec::new();
    let mut unfailed = None;
    for (name, scheduled, early, answered, forced, reopen, split) in CASES {
        let case = Case {
            name,
            scheduled,
            early,
            answered,
            forced,
            reopen,
            refiled: split,
        };
        armed();
        let refiled = refiled(pack, program, &dir, &case).and_then(|mut refiled| {
            (refiled.kept, refiled.records) = stored(pack, &dir.join(case.name))?;
            Ok(refiled)
        });
        let pass = match refiled {
            Ok(refiled) => {
                println!(
                    "refiled {}",
                    serde_json::json!({
                        "case": case.name,
                        "unrefiled": refiled.unrefiled,
                        "thrown": refiled.thrown,
                        "forwarded": refiled.forwarded,
                        "outline": refiled.outline,
                        "page": refiled.page,
                        "deployed": refiled.deployed,
                        "failures": refiled.failures,
                        "torn": refiled.torn,
                        "told": refiled.told,
                        "kept": refiled.kept,
                        "records": refiled.records,
                    })
                );
                if case.name == "framed rewritten" {
                    unfailed = Some((refiled.kept, refiled.records));
                }
                refiled.pass(case.forced)
                    && (case.reopen != Reopen::Refused
                        || unfailed == Some((refiled.kept, refiled.records)))
            }
            Err(error) => {
                eprintln!("refiled {}: {error}", case.name);
                false
            }
        };
        if !pass {
            red.push(case.name);
        }
    }
    match corrected(pack, program, &dir) {
        Ok(split) => {
            println!(
                "refiled {}",
                serde_json::json!({ "case": "corrected", "split": split })
            );
            if split != "ran" {
                red.push("corrected");
            }
        }
        Err(error) => {
            eprintln!("refiled corrected: {error}");
            red.push("corrected");
        }
    }
    let pass = red.is_empty();
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "every block a split created on the device leaves a held outline by its minted id once its push is answered, a forwarded split's block is named by the deployment's id, and the outline and page end holding the deployment's blocks",
            "red": red,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
