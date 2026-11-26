//! Plain reopens and the away cases.

use super::super::driver::Deployment;
use remote::{Command, Input};
use std::path::Path;
use std::sync::Arc;
use storage::EmbeddedStore;

use super::{Answers, Ended, Played, Pushes, ROW, Setup, fresh, leave, replaced, scope, written};

#[derive(Clone, Copy)]
pub(super) enum Plain {
    Held,
    Dropped,
    Deferred,
    Reopened,
    Left,
    LeftThenDropped,
    Identity,
}

/// A driver standing over the store the played one left, with the deployment's state carried.
impl Played {
    pub(super) fn restarted(
        mut played: Self,
        reader: &Arc<EmbeddedStore>,
        entropy: &mut value::Entropy,
        setup: Setup,
        quiet: bool,
    ) -> Result<Self, String> {
        let log = std::mem::take(&mut played.log);
        let stashed = std::mem::take(&mut played.stashed);
        let served = std::mem::take(&mut played.served);
        let (pushed, fielded) = (played.pushed, played.fielded);
        let Self { driver, .. } = played;
        drop(driver.retire());
        let (mut next, _) = Self::served(Arc::clone(reader), entropy, setup, &[], served)?;
        next.log = log;
        next.stashed = stashed;
        next.pushed += pushed;
        next.fielded += fielded;
        next.quiet = quiet;
        Ok(next)
    }
}

/// What the write of `plain` left: fields waiting, let go, records pushed, field rows pushed,
/// and for a dropped query the store subscriptions held once dropped and once its field landed,
/// and the bytes the driver sent between.
pub(super) struct Planed {
    pub(in super::super) waiting: usize,
    pub(in super::super) let_go: u64,
    pub(in super::super) pushed: usize,
    pub(in super::super) fielded: usize,
    pub(in super::super) held: (usize, usize),
    pub(in super::super) sent: usize,
}

/// docs/spec/sync/pages.yaml, Held, Closing; docs/spec/fields/log.yaml, Unlanded, Owed: a write of
/// a field of a row only a plain query returns, the query held through its push or dropped before
/// its field's log lands or before the deployment shows its row, the store reopened or its
/// identity accepted between.
pub(super) fn plain(dir: &Path, case: Plain) -> Result<Planed, String> {
    let dropped = !matches!(case, Plain::Held);
    let setup = Setup {
        answers: if matches!(case, Plain::Held | Plain::Deferred | Plain::Left) {
            Answers::Now
        } else {
            Answers::Withheld
        },
        pushes: Pushes::Merged,
        pages: 1,
        plain: true,
        ..Setup::default()
    };
    let name = match case {
        Plain::Held => "plain-held",
        Plain::Dropped => "plain-dropped",
        Plain::Deferred => "plain-deferred",
        Plain::Reopened => "plain-reopened",
        Plain::Left => "plain-left",
        Plain::LeftThenDropped => "plain-left-dropped",
        Plain::Identity => "plain-identity",
    };
    let shown = matches!(case, Plain::Deferred | Plain::Left);
    let (store, mut entropy) = fresh(dir, name, setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    played.quiet = shown;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let subscriptions = |store: &EmbeddedStore| {
        store
            .remote()
            .subscription()
            .list()
            .map(|list| list.len())
            .map_err(|error| error.to_string())
    };
    let mut held = (0, 0);
    let mut sent = 0;
    if dropped {
        let from = played.sent;
        match case {
            Plain::Left | Plain::LeftThenDropped => played.scoped(11, leave("notes:get"))?,
            _ => played.scoped(11, scope(&[], &["notes:get"]))?,
        }
        if matches!(case, Plain::LeftThenDropped) {
            played.scoped(13, scope(&[], &["notes:get"]))?;
        }
        sent += played.sent - from;
        played = match case {
            Plain::Reopened | Plain::Left => {
                Played::restarted(played, &reader, &mut entropy, setup, shown)?
            }
            Plain::Identity => {
                played.call(20, Command::Authenticate { provider: None });
                played.drain()?;
                played.accepted("")?;
                played
            }
            _ => played,
        };
        let held_now = |played: &Played| {
            if matches!(case, Plain::Left) {
                Ok(played.settlements)
            } else {
                subscriptions(&reader)
            }
        };
        held.0 = held_now(&played)?;
        let after = played.sent;
        played.answers = Answers::Now;
        let waiting = std::mem::take(&mut played.withheld);
        let queries = if shown {
            played.log.append(&mut played.stashed);
            played.feeds.keys().copied().collect()
        } else {
            waiting
        };
        let updates = queries
            .into_iter()
            .map(|query| played.tail(query, shown))
            .collect::<Vec<_>>();
        played.transition(&updates);
        played.drain()?;
        held.1 = held_now(&played)?;
        sent += played.sent - after;
    }
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok(Planed {
        waiting,
        let_go: reader.fields().let_go(),
        pushed: played.pushed,
        fielded: played.fielded,
        held,
        sent,
    })
}

/// docs/spec/sync/auth/switch.yaml, `Ends`; docs/spec/sync/pages.yaml, Held: an identity moves the
/// store while a dropped query's page lingers on an unanswered write.
pub(super) fn plain_moved(dir: &Path) -> Result<(usize, usize, Ended, usize, u64), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        plain: true,
        ..Setup::default()
    };
    let (store, mut entropy) = fresh(dir, "plain-moved", setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.scoped(11, scope(&[], &["notes:get"]))?;
    let lingering = played.followed();
    let opened = played.opened;
    played.call(20, Command::Authenticate { provider: None });
    played.drain()?;
    played.accepted(MOVED)?;
    let (opened, ended) = (played.opened - opened, played.ended.clone());
    let (pushed, queued) = replaced(played, &reader, &mut entropy, setup)?;
    Ok((lingering, opened, ended, pushed, queued))
}

pub(super) fn moved_gate(dir: &Path) -> Result<bool, String> {
    let (lingering, opened, ended, pushed, queued) = plain_moved(dir)?;
    let closed = matches!(ended, Some(Ok(())));
    let held = lingering == 1 && opened == 0 && closed && pushed == 0 && queued == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "plain: moved to another partition with a dropped page lingering, the session ends and restarts",
            "records pushed",
            (1, 1),
            (pushed, pushed),
            &format!(
                "= 0, {lingering} lingering before, {opened} opened, ended closed {closed}, 1 restart, {queued} queued in the left (= 1)"
            ),
            held
        )
    );
    Ok(held)
}

/// docs/spec/sync/pages.yaml, Closing: a left page's row written offline (drain-text).
pub(super) fn plain_away(dir: &Path) -> Result<(usize, usize, usize, usize), String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        plain: true,
        ..Setup::default()
    };
    let (store, mut entropy) = fresh(dir, "plain-away", setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    played.scoped(11, leave("notes:get"))?;
    super::super::lacked::rich(&reader, "m1", ROW, &value)?;
    let mut played = Played::restarted(played, &reader, &mut entropy, setup, false)?;
    played.drain()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, played.watches, played.pushed, played.fielded))
}

pub(super) fn plain_away_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, watches, pushed, fielded) = plain_away(dir)?;
    let held = waiting == 0 && watches > 0 && pushed == 1 && fielded == 1;
    println!(
        "{}",
        super::super::gate(
            "H1",
            "plain: a left query's row written offline, its page watched once the store reopens",
            "field rows pushed",
            (1, 1),
            (fielded, fielded),
            &format!("= 1, {waiting} waiting, {watches} watches, {pushed} pushed"),
            held
        )
    );
    Ok(held)
}

/// What the partition moved to holds of the left one's answers, and what the left one queues.
pub(super) struct Away {
    pub(in super::super) rows: i64,
    pub(in super::super) pages: usize,
    pub(in super::super) mapped: bool,
    pub(in super::super) queued: u64,
    pub(in super::super) ended: usize,
}

pub(super) const MOVED: &str = "user|moved";

pub(super) fn away(deployment: &Deployment, hosted: Option<&str>) -> Result<Away, String> {
    let store = &deployment.store;
    if store.identity().key() != MOVED {
        return Err("the identity read did not move the store".to_owned());
    }
    let failed = |error: storage::StorageError| error.to_string();
    let rows = store.doc().count().read("notes").map_err(failed)?;
    let pages = store.remote().held().list().map_err(failed)?.len();
    let mapped = match hosted.and_then(value::RowId::decode) {
        Some(id) => store.id().mapping("notes", id).map_err(failed)?.is_some(),
        None => false,
    };
    store
        .identity()
        .write("unauthenticated", None, None)
        .map_err(failed)?;
    let queued = store.remote().pending().queued().map_err(failed)?.count;
    Ok(Away {
        rows,
        pages,
        mapped,
        queued: u64::try_from(queued).unwrap_or(u64::MAX),
        ended: deployment.ended,
    })
}

pub(super) fn partitioned(
    dir: &Path,
    name: &str,
) -> Result<(Deployment, Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, mut entropy) = super::super::driver::store(dir, name)?;
    super::super::driver::prepare(&store, &crate::fixture::device::schema())
        .and_then(|()| store.identity().write("unauthenticated", None, None))
        .map_err(|error| error.to_string())?;
    let mut deployment =
        super::super::driver::entered(Arc::clone(&store), value::Entropy::new(entropy.read()), 1)?;
    deployment.drain()?;
    deployment.moved()?;
    Ok((deployment, store, entropy))
}

/// The identity read again and answered in [`MOVED`], nothing after it answered.
pub(super) fn moved_away(deployment: &mut Deployment) -> Result<(), String> {
    deployment.input(Input::Call {
        call: 40,
        command: Command::Authenticate { provider: None },
    });
    deployment.drain()?;
    let identity = deployment.identity.ok_or("the session read no identity")?;
    let answer = format!(
        r#"{{"contractId":"{}","identityKey":"{MOVED}","identity":{{"tokenIdentifier":"moved"}},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
        storage::CURRENT_WIRE_CONTRACT_ID
    );
    deployment.transition(deployment.version.0, &[(identity, answer)]);
    deployment.sent();
    Ok(())
}

/// docs/spec/sync/auth/switch.yaml, Ends; docs/spec/sync/pages.yaml, Echo
pub(super) fn staged_away(dir: &Path) -> Result<Away, String> {
    let (mut deployment, store, _) = partitioned(dir, "staged-away")?;
    super::super::driver::queue(&store, "pushed", None).map_err(|error| error.to_string())?;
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
    let hosted = super::super::store::convex_id(900_003);
    deployment
        .mints
        .insert(crate::fixture::minted("notes", 0), hosted.clone());
    deployment.resolves = Some(Vec::new());
    let watch = deployment.watch("pg0").ok_or("no watch of the page")?;
    let changed = format!(
        r#"{{"pageId":"pg0","removed":[],"changes":[{{"table":"notes","rowId":"{hosted}","fields":{{"body":{{"text":"x","marks":[]}}}}}}],"files":[]}}"#
    );
    deployment.transition(deployment.version.0, &[(watch, changed)]);
    deployment.drain()?;
    let resolves = deployment
        .resolves
        .take()
        .filter(|held| !held.is_empty())
        .ok_or("the staged page write asked no resolve")?;
    moved_away(&mut deployment)?;
    deployment.transition(deployment.version.0, &resolves);
    deployment.sent();
    away(&deployment, Some(&hosted))
}

/// docs/spec/sync/auth/switch.yaml, Ends: restored pages answered after the move.
pub(super) fn restored_away(dir: &Path) -> Result<Away, String> {
    let (deployment, _, mut entropy) = partitioned(dir, "restored-away")?;
    let (store, pages) = deployment.close();
    let mut deployment =
        super::super::driver::entered(store, value::Entropy::new(entropy.read()), 1)?
            .holding(pages);
    deployment.silent = true;
    deployment.drain()?;
    let watch = deployment
        .watch("pg0")
        .ok_or("the restored page is not watched")?;
    moved_away(&mut deployment)?;
    deployment.transition(
        deployment.version.0,
        &[(watch, Deployment::page(Some("pg0"), 0, "c", "changed"))],
    );
    deployment.sent();
    away(&deployment, None)
}

pub(super) fn away_gate(dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (name, played, queued) in [
        (
            "moved away: a page write staged on its resolve, answered after the move",
            staged_away(dir)?,
            1,
        ),
        (
            "moved away: the pages restored at open, their watches answered after the move",
            restored_away(dir)?,
            0,
        ),
    ] {
        let Away {
            rows,
            pages,
            mapped,
            queued: kept,
            ended,
        } = played;
        let held = rows == 0 && pages == 0 && !mapped && kept == queued && ended == 1;
        println!(
            "{}",
            super::super::gate(
                "H1",
                name,
                "rows and page records of the left partition in the one moved to",
                (1, 1),
                (rows, rows),
                &format!(
                    "= 0, {pages} page records, mapped {mapped}, {kept} records queued in the left (= {queued}), {ended} ends (= 1)"
                ),
                held
            )
        );
        pass &= held;
    }
    Ok(pass)
}

pub(super) fn plain_gate(dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (case, name) in [
        (
            Plain::Held,
            "plain: a write of a field of a row a held plain query returns merges",
        ),
        (
            Plain::Dropped,
            "plain: the query dropped before the field's log lands lingers and merges",
        ),
        (
            Plain::Deferred,
            "plain: the query dropped before the deployment shows the row lingers until it does",
        ),
        (
            Plain::Reopened,
            "plain: a dropped query's page still lingers in a reopened store",
        ),
        (
            Plain::Identity,
            "plain: a dropped query's page still lingers once an identity is accepted in the partition",
        ),
        (
            Plain::Left,
            "plain: a left query's page owed a row lingers in a reopened store",
        ),
        (
            Plain::LeftThenDropped,
            "plain: a query dropped after it left, its field unanswered, is let go once answered",
        ),
    ] {
        let dropped = !matches!(case, Plain::Held);
        let Planed {
            waiting,
            let_go,
            pushed,
            fielded,
            held,
            sent,
        } = plain(dir, case)?;
        let merged = waiting == 0 && let_go == 0 && pushed == 1 && fielded == 1;
        let released = !dropped || held == (1, 0);
        println!(
            "{}",
            super::super::gate(
                "H1",
                name,
                "field rows pushed",
                (1, 1),
                (fielded, fielded),
                &format!(
                    "= 1, {waiting} waiting, {let_go} let go, {pushed} pushed, subscriptions {} then {}, {sent} bytes sent",
                    held.0, held.1
                ),
                merged && released
            )
        );
        pass &= merged && released;
    }
    Ok(pass)
}
