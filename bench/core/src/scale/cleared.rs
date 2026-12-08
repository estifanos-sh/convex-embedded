//! `cleared [dir]`: a clear of a partition whose push is on the wire, its answer lost
//! (docs/spec/sync/auth/partitions.yaml, Clear, Unpushed), on a store holding `n` and `10n` rows:
//!
//! - `switched`: the clear, then another identity's session, then the cleared one's again. The
//!   other's frames never name the cleared partition's replica, and the cleared push goes again
//!   under its own replica alone, so the deployment runs it once;
//! - `reopened`: the session ended with the answer lost, the clear with no session, the store
//!   closed and opened again, then a session. The kept queue goes again under its replica and
//!   settles once.
//!
//! - `cleared twice`: the clear, and a second one before the push is answered: the second keeps
//!   the same replica, queue and reclaimed counter; then `switched twice`, the two clears followed
//!   by the other identity's session;
//! - `refused`: the clear, then the push answered refused for good: it settles rejected and the
//!   partition rotates, deferred no longer.
//!
//! In each, once the push is answered the partition takes a new replica, and the clear's store
//! lookups and steps are counted (docs/spec/sync/auth/partitions.yaml, Clear, the cost of what the
//! queue names).

use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use remote::{Command, Effect, Input};
use storage::EmbeddedStore;
use value::{Hex, Object, Value};

use super::driver::{
    NONE, SIGNED_OUT, connecting, granted, identity_read, linked, moved_identity, prepare, queue,
    requested, response, store,
};
use crate::fixture::device::schema;

const OTHER: &str = "user|moved";

/// What a clear with a push on the wire came to.
struct Cleared {
    /// The replicas the cleared partition's push went under, each one run on the deployment.
    runs: u64,
    /// The other identity's frames that named the cleared partition's replica.
    foreign: u64,
    /// The queue the clear kept, and the counter its replica is reclaimed through.
    kept: usize,
    reclaimed: Option<u64>,
    /// Whether the partition stood on a new replica once its push was answered, and its queue.
    rotated: bool,
    left: usize,
    /// A second clear's: whether it kept the replica, the queue and the reclaimed counter the
    /// first left, none without one.
    again: Option<bool>,
    /// The pushes the answer settled refused.
    failed: usize,
    /// The store lookups and the entries its scans stepped onto, over the first clear.
    cost: (u64, u64),
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a `map_err` hands each error over by value"
)]
fn failed(error: impl ToString) -> String {
    error.to_string()
}

/// The replica and mutation id of each push record among `effects`.
fn pushed(effects: &[Effect]) -> Vec<(String, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Send { frame, .. } => serde_json::from_str::<serde_json::Value>(frame).ok(),
            _ => None,
        })
        .filter(|frame| frame["type"] == "Mutation")
        .flat_map(|frame| {
            let request = &frame["args"][0]["request"];
            let replica = request["replicaId"].as_str().unwrap_or_default().to_owned();
            request["records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(move |record| {
                    (
                        replica.clone(),
                        record["s"].as_str().unwrap_or_default().to_owned(),
                    )
                })
        })
        .collect()
}

fn frames_naming(effects: &[Effect], replica: &str) -> u64 {
    let named = effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Send { frame, .. } if frame.contains(replica)))
        .count();
    u64::try_from(named).unwrap_or(u64::MAX)
}

fn replica(store: &EmbeddedStore) -> Result<String, String> {
    Ok(Hex::encode(&store.replica().id().map_err(failed)?))
}

/// A session of the store's signed-out partition: its push answered `answer`, then a turn, which
/// takes the partition's next replica once nothing it reclaimed is unanswered. Every push it sent
/// before the answer, and the pushes the answer settled refused.
fn settled(
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
    answer: &str,
) -> Result<(Vec<(String, String)>, usize), String> {
    let (mut driver, socket, flight) = linked(store, entropy)?;
    let sent = pushed(&flight);
    let request = requested(&flight).ok_or("the cleared partition's push was not sent again")?;
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &response(request, answer),
        },
    );
    let (accepted, failed) = driver
        .effects()
        .iter()
        .fold((0, 0), |(accepted, failed), effect| match effect {
            Effect::Tick(tick) => (accepted + tick.push_accepted, failed + tick.push_failed),
            _ => (accepted, failed),
        });
    if accepted + failed != 1 {
        return Err("the cleared partition's push did not settle".to_owned());
    }
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Pull {
                local_progress: true,
            },
        },
    );
    driver.effects();
    Ok((sent, failed))
}

/// A push refused for good, as the deployment answers a record it will never admit.
const REFUSED: &str = r#"{"outcome":"rejected","readyThrough":0,"rows":[],"error":{"code":"EMBEDDED_REJECTED","reason":"refused"}}"#;

/// The store `n` rows and one queued push in its signed-out partition, a session that sent the
/// push, and the clear with its answer lost, while the session runs or once it ended.
struct Inflight {
    store: Arc<EmbeddedStore>,
    entropy: value::Entropy,
    /// The replica the push went under.
    left: String,
    /// The queue and reclaimed counter the clear left, and its store lookups and steps.
    kept: usize,
    reclaimed: Option<u64>,
    cost: (u64, u64),
}

fn flying(dir: &Path, name: &str, n: usize, during: bool) -> Result<Inflight, String> {
    let (store, mut entropy) = store(dir, name)?;
    (|| {
        prepare(&store, &schema())?;
        granted(&store, n)?;
        queue(&store, "cleared", None)
    })()
    .map_err(failed)?;
    let left = replica(&store)?;
    let (driver, _, flight) = linked(Arc::clone(&store), value::Entropy::new(entropy.read()))?;
    if !pushed(&flight).iter().any(|(by, _)| *by == left) {
        return Err("the push did not go before the clear".to_owned());
    }
    let counted = |store: &EmbeddedStore| {
        (
            store.maintenance().counters().operations,
            store.maintenance().steps(),
        )
    };
    if !during {
        drop(driver);
    }
    let before = counted(&store);
    store.identity().clear(&[]).map_err(failed)?;
    let after = counted(&store);
    Ok(Inflight {
        kept: store.remote().pending().read().map_err(failed)?.mutations,
        reclaimed: store.fields().reclaim().map_err(failed)?,
        cost: (after.0 - before.0, after.1 - before.1),
        store,
        entropy,
        left,
    })
}

/// A second clear of the partition `flown` cleared, before its push is answered: whether it kept
/// the replica, the queue and the reclaimed counter the first left.
fn again(flown: &Inflight) -> Result<bool, String> {
    flown.store.identity().clear(&[]).map_err(failed)?;
    Ok(replica(&flown.store)? == flown.left
        && flown
            .store
            .remote()
            .pending()
            .read()
            .map_err(failed)?
            .mutations
            == flown.kept
        && flown.store.fields().reclaim().map_err(failed)? == flown.reclaimed)
}

/// The clear (`twice`, two of them), another identity's session with a push of its own, then the
/// cleared partition's.
fn switched(dir: &Path, n: usize, twice: bool) -> Result<Cleared, String> {
    let flown = flying(dir, &format!("switched-{n}-{twice}"), n, true)?;
    let again = twice.then(|| again(&flown)).transpose()?;
    let Inflight {
        store,
        mut entropy,
        left,
        kept,
        reclaimed,
        cost,
    } = flown;
    let mut tokened = Object::new();
    tokened.insert("tokenIdentifier", Value::String("moved".to_owned()));
    store
        .identity()
        .write(OTHER, Some(&Value::Object(tokened)), None)
        .map_err(failed)?;
    queue(&store, "other", None).map_err(failed)?;
    let mut driver = super::driver::open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        remote::Operations::default(),
    )?;
    let (socket, _, mut effects) = connecting(&mut driver)?;
    let (query, version) = identity_read(&effects).ok_or("the other session read no identity")?;
    driver.input(
        value::Time::ZERO,
        Input::Frame {
            socket,
            text: &moved_identity(query, version, true),
        },
    );
    effects.extend(driver.effects());
    let other = pushed(&effects);
    if !other.iter().any(|(_, id)| id == "other") {
        return Err("the other identity's push was not sent".to_owned());
    }
    let foreign = frames_naming(&effects, &left);
    drop(driver);
    store
        .identity()
        .write(SIGNED_OUT, None, None)
        .map_err(failed)?;
    let mut runs = BTreeSet::new();
    runs.insert(left.clone());
    let (sent, refused) = settled(Arc::clone(&store), entropy, NONE)?;
    for (by, id) in sent {
        if id == "cleared" {
            runs.insert(by);
        }
    }
    Ok(Cleared {
        runs: u64::try_from(runs.len()).unwrap_or(u64::MAX),
        foreign,
        kept,
        reclaimed,
        rotated: replica(&store)? != left,
        left: store.remote().pending().read().map_err(failed)?.mutations,
        again,
        failed: refused,
        cost,
    })
}

/// The clear, a second (`twice`) or none, then the partition's own session, its push answered
/// `answer`.
fn answered(dir: &Path, n: usize, twice: bool, answer: &str) -> Result<Cleared, String> {
    let name = format!("answered-{n}-{twice}-{}", answer.len());
    let flown = flying(dir, &name, n, true)?;
    let again = twice.then(|| again(&flown)).transpose()?;
    let Inflight {
        store,
        entropy,
        left,
        kept,
        reclaimed,
        cost,
    } = flown;
    let mut runs = BTreeSet::new();
    runs.insert(left.clone());
    let (sent, refused) = settled(Arc::clone(&store), entropy, answer)?;
    for (by, id) in sent {
        if id == "cleared" {
            runs.insert(by);
        }
    }
    Ok(Cleared {
        runs: u64::try_from(runs.len()).unwrap_or(u64::MAX),
        foreign: 0,
        kept,
        reclaimed,
        rotated: replica(&store)? != left,
        left: store.remote().pending().read().map_err(failed)?.mutations,
        again,
        failed: refused,
        cost,
    })
}

/// The session ended with the push's answer lost, the clear with no session, the store closed and
/// opened again as a host opens it, then a session.
#[expect(
    clippy::arc_with_non_send_sync,
    reason = "the store's held fields share their runs by `Rc`; a gate reaches its store on one thread"
)]
fn reopened(dir: &Path, n: usize) -> Result<Cleared, String> {
    let name = format!("reopened-{n}");
    let Inflight {
        store,
        mut entropy,
        left,
        kept,
        reclaimed,
        cost,
    } = flying(dir, &name, n, false)?;
    drop(store);
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let store = Arc::new(
        EmbeddedStore::open(
            &path,
            "",
            SIGNED_OUT,
            entropy.read(),
            crate::KEY,
            value::Time::ZERO,
        )
        .map_err(failed)?,
    );
    store.migration().prepare(&schema()).map_err(failed)?;
    let mut runs = BTreeSet::new();
    let (sent, refused) = settled(Arc::clone(&store), entropy, NONE)?;
    for (by, id) in sent {
        if id == "cleared" {
            runs.insert(by);
        }
    }
    Ok(Cleared {
        runs: u64::try_from(runs.len()).unwrap_or(u64::MAX),
        foreign: 0,
        kept,
        reclaimed,
        rotated: replica(&store)? != left,
        left: store.remote().pending().read().map_err(failed)?.mutations,
        again: None,
        failed: refused,
        cost,
    })
}

fn reclaimed(through: Option<u64>) -> String {
    through.map_or_else(|| "nothing".to_owned(), |through| through.to_string())
}

fn report(case: &str, n: usize, few: &Cleared, many: &Cleared) -> bool {
    let again = |cleared: &Cleared| {
        cleared.again.map_or_else(
            || "no second clear".to_owned(),
            |kept| format!("again kept {kept}"),
        )
    };
    println!(
        "cleared {case} {n} and {} rows: the clear kept {} and {} queued, reclaimed through {} and {}, {} and {}; the push went under {} and {} replicas, {} and {} refused; {} and {} other frames named the cleared replica; rotated {} and {}, {} and {} left queued; the clear took {} and {} lookups, {} and {} steps",
        10 * n,
        few.kept,
        many.kept,
        reclaimed(few.reclaimed),
        reclaimed(many.reclaimed),
        again(few),
        again(many),
        few.runs,
        many.runs,
        few.failed,
        many.failed,
        few.foreign,
        many.foreign,
        few.rotated,
        many.rotated,
        few.left,
        many.left,
        few.cost.0,
        many.cost.0,
        few.cost.1,
        many.cost.1
    );
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let mut pass = super::one(
        "Unpushed",
        &format!("replicas a push on the wire at a clear went under, {case}"),
        "replicas",
        n,
        few.runs,
        many.runs,
    );
    pass &= super::none(
        "Unpushed",
        &format!("another identity's frames naming the cleared replica, {case}"),
        "frames",
        n,
        few.foreign,
        many.foreign,
    );
    pass &= super::none(
        "Clear",
        &format!("pushes left queued once the kept push was answered, {case}"),
        "pushes",
        n,
        u64::try_from(few.left).unwrap_or(u64::MAX),
        u64::try_from(many.left).unwrap_or(u64::MAX),
    );
    pass &= super::flat(
        "Clear",
        &format!("store lookups of a clear keeping one queued push, {case}"),
        "lookups",
        n,
        few.cost.0,
        many.cost.0,
    );
    pass &= super::flat(
        "Clear",
        &format!("entries a clear keeping one queued push stepped onto, {case}"),
        "steps",
        n,
        few.cost.1,
        many.cost.1,
    );
    pass && few.rotated
        && many.rotated
        && few.kept == 1
        && many.kept == 1
        && few.again != Some(false)
        && many.again != Some(false)
}

pub(super) fn gates(dir: &Path, n: usize) -> Result<bool, String> {
    let mut pass = report(
        "switched",
        n,
        &switched(dir, n, false)?,
        &switched(dir, 10 * n, false)?,
    );
    pass &= report("reopened", n, &reopened(dir, n)?, &reopened(dir, 10 * n)?);
    pass &= report(
        "cleared twice",
        n,
        &answered(dir, n, true, NONE)?,
        &answered(dir, 10 * n, true, NONE)?,
    );
    pass &= report(
        "switched twice",
        n,
        &switched(dir, n, true)?,
        &switched(dir, 10 * n, true)?,
    );
    let (few, many) = (
        answered(dir, n, false, REFUSED)?,
        answered(dir, 10 * n, false, REFUSED)?,
    );
    pass &= report("refused", n, &few, &many);
    pass &= super::one(
        "Clear",
        "pushes kept by a clear and answered refused, settled rejected",
        "pushes",
        u64::try_from(n).unwrap_or(u64::MAX),
        u64::try_from(few.failed).unwrap_or(u64::MAX),
        u64::try_from(many.failed).unwrap_or(u64::MAX),
    );
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = args.first().map_or_else(
        || std::env::temp_dir().join("cleared-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(&dir, 50);
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
