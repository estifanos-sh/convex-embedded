//! The core's gates over an application's pack, each counted at `n` and `10n` and printed as the
//! `gate` lines `packages/embedded/bench/run.ts --race scale` reads:
//!
//! - `tick`: the bytes and allocations of a replication turn's `tick` effect as rows change
//!   (`tick.rs`);
//! - `host`: the allocations of a native host loop reading one turn's effects as their number and
//!   their answers grow (`host.rs`);
//! - `auth <pack>`: what one `setAuth` costs the core with `n` watches open (`auth.rs`, the
//!   `device` feature).
//! - `keystrokes <pack> <socket> [dir]`: what a keystroke into a row of a long list costs the core
//!   while every page of the list is watched, at `n` and `10n` rows (`keystrokes.rs`).
//! - `sized <pack> <socket> [dir]`: a collaborative record past Convex's document bound is refused
//!   `EMBEDDED_INADMISSIBLE` as its push is minted, kept whole, and reaches no deployment call
//!   (`sized.rs`).
//! - `exhausted <pack> [dir]`: a mutation whose handler holds past Convex's function memory limit
//!   answers `limitExceeded` with Convex's text and writes nothing (`exhausted.rs`).
//! - `created <notes pack> <socket> [dir]`: a new page of the notes demo resolves on its device
//!   and its view opens from it, before the deployment answers (`paired/created.rs`).
//! - `spaced <notes pack> <socket> [dir]`: what one keystroke's push and settle cost the deployment
//!   when two members of one notes-demo space type into one page's blocks, at queue depths 1, 19
//!   and 1,000 (`paired/spaced.rs`).
//! - `answers <pack> <socket> [dir]`: the component calls and documents a held page's answer of
//!   plain rows makes, untouched and rendered by its account scope (`paired/answers.rs`).
//! - `dormant <pack> <socket> [dir]`: a reopened query's answers while a row it reads is held only
//!   by a dormant page or a page roused and not yet answered, and a page array's answer
//!   (`paired/dormant.rs`).
//! - `withheld <pack> <socket> [dir]`: a boolean over a row its query never returns names the row
//!   in no frame the deployment sends (`withheld.rs`).
//! - `pushed <pack> <socket> [dir]`: what one keystroke's push costs the deployment at queue depths
//!   1, 19 and 1,000: its component calls, documents and write conflicts (`pushed.rs`).
//! - `queried <pack> <socket> [dir]`: the query-set frames an online keystroke into a held note
//!   and a reconnect with 19 queued send (`queried.rs`).
//! - `answered <pack> <socket> [dir]`: one call of many pushes typed offline into one held text,
//!   the bytes of the views their answers render, linear in the pushes (`answered.rs`).
//! - `fielded`: what the meter predicts a record's replay reads over the rows its fields name
//!   (`fielded.rs`).
//! - `held`: what the meter predicts a record's replay spends over the held fields it writes,
//!   against what a cloud deployment counted for one (`held.rs`).
//! - `inserted`: what the meter predicts a record's replay writes over the rows it inserts of a
//!   table no collaborative value names, against plain Convex's row each (`inserted.rs`).
//! - `bounded <pack> [dir]`: whether that process's resident footprint plateaus as the store
//!   grows from 1,000 to 100,000 rows under the same watches (`bounded.rs`).
//! - `sign <pack> [dir]`: the core's install of a signed pack, its refusals of a changed, unsigned
//!   or foreign one, and what verifying costs (`sign.rs`, the `device` feature).
//! - `sealer`: the device's keys against what a deployment answers it (`sealer/attacks.rs`), and
//!   `layouts <path>`: every frozen layout the sealer holds (`sealer/layouts.rs`).
//! - `urls`: the core's lease accounting over seeded random histories of subscribers.
//! - `rejoins`: what rejoining `n` and `10n` relaunched calls by their receipts reads, and that
//!   each replay joins its relaunched call.

mod answered;
mod auth;
mod bounded;
mod device;
pub(crate) mod edited;
mod exhausted;
mod fielded;
mod heavy;
mod held;
mod host;
mod inserted;
mod keysload;
mod keystrokes;
mod landed;
mod paired;
mod pushed;
mod queried;
mod sealer;
mod searched;
mod sign;
mod sized;
mod tick;
mod watched;
mod withheld;

use std::process::ExitCode;

use bench_driver::scale::driver;
use bench_store::scale::store;
use bench_trace::{flat, gate, linear, lines, none, one, within};

/// A scale gate's red the integrator listed in `packages/embedded/bench/oracle/reds.json` (a row
/// of side `scale` naming its `item` and `gate`): debt its owner's lane
/// deletes the row for when it fixes it, and the growth it stood at. A listed red no worse than
/// listed is reported, not failed; one grown worse, and a listed row no longer red, fail.
pub(crate) struct Listed {
    pub(crate) growth: f64,
    pub(crate) owner: String,
}

impl Listed {
    /// The row listing gate `gate` of `item`, if any.
    pub(crate) fn find(item: &str, gate: &str) -> Result<Option<Self>, String> {
        let rows = serde_json::from_str::<serde_json::Value>(include_str!(
            "../../../packages/embedded/bench/oracle/reds.json"
        ))
        .map_err(|error| format!("bench/oracle/reds.json: {error}"))?;
        let text = |row: &serde_json::Value, key: &str| row.get(key)?.as_str().map(str::to_owned);
        let Some(row) = rows.as_array().and_then(|rows| {
            rows.iter().find(|row| {
                text(row, "side").as_deref() == Some("scale")
                    && text(row, "item").as_deref() == Some(item)
                    && text(row, "gate").as_deref() == Some(gate)
            })
        }) else {
            return Ok(None);
        };
        row.get("growth")
            .and_then(serde_json::Value::as_f64)
            .zip(text(row, "owner"))
            .map(|(growth, owner)| Some(Self { growth, owner }))
            .ok_or_else(|| format!("bench/oracle/reds.json: {item} {gate} lacks growth or owner"))
    }
}

/// docs/spec/queries/watches.yaml, Urls: the core's lease accounting over seeded random histories
/// of subscribers and publications, at `n` and `10n` cases.
fn urls() -> Result<Vec<String>, String> {
    let (n, m) = (100, 1_000);
    let (differ, idle, revoked) = kernel::Fan::urls(n);
    let (differ_m, idle_m, revoked_m) = kernel::Fan::urls(m);
    let held = differ == 0 && differ_m == 0;
    let quiet = idle == 0 && idle_m == 0;
    let shown = revoked == 0 && revoked_m == 0;
    let lines = vec![
        gate(
            "S2",
            "fan URLs",
            "random subscriber histories whose held URLs differ from those their answers name",
            (u64::from(n), u64::from(m)),
            (differ, differ_m),
            "= 0",
            held,
        ),
        gate(
            "S2",
            "fan URL leases, no file changed",
            "leases an edit naming no file moved",
            (u64::from(n), u64::from(m)),
            (idle, idle_m),
            "= 0",
            quiet,
        ),
        gate(
            "S2",
            "fan URLs given up while shown",
            "URLs given up while a subscriber whose edits did not land shows an answer naming them",
            (u64::from(n), u64::from(m)),
            (revoked, revoked_m),
            "= 0",
            shown,
        ),
    ];
    if held && quiet && shown {
        Ok(lines)
    } else {
        Err(lines.join("\n"))
    }
}

/// docs/spec/runtime/tabs.yaml, Suspended; docs/spec/mutations/online.yaml, Offline: the receipts
/// `n` and `10n` relaunched calls' replays read to join them; docs/spec/storage/end.md, Corrupt: the
/// barriers and deferred calls placing `n` and `10n` kept forwards a corrupt end carried rebuilds,
/// behind as many calls deferred since and all at one barrier, in the two batches an emptying
/// places (the requeue's waiting forwards, then the replays'), and whether each finds its own call.
fn rejoins() -> ExitCode {
    let (n, m) = (100, 1_000);
    let (small, joined) = kernel::Rejoined::new(n).rejoin();
    let (large, joined_m) = kernel::Rejoined::new(m).rejoin();
    let read = linear(
        "S2",
        "relaunched rejoins",
        "receipts read",
        u64::from(n),
        small,
        large,
    );
    let all = joined == n && joined_m == m;
    println!(
        "{}",
        gate(
            "S2",
            "relaunched rejoins joined",
            "replays joined to their relaunched call",
            (u64::from(n), u64::from(m)),
            (joined, joined_m),
            "= n",
            all,
        )
    );
    let (small, kept) = kernel::Kept::new(n).relaunch();
    let (large, kept_m) = kernel::Kept::new(m).relaunch();
    let looked = linear(
        "S2",
        "kept forwards rejoin",
        "barriers and deferred calls the placements rebuilt",
        u64::from(n),
        small,
        large,
    );
    let own = kept == n && kept_m == m;
    println!(
        "{}",
        gate(
            "S2",
            "kept forwards rejoin their call",
            "kept forwards a corrupt end carried placed under their own call",
            (u64::from(n), u64::from(m)),
            (kept, kept_m),
            "= n",
            own,
        )
    );
    if read && all && looked && own {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked: a reset carries
/// the call an open reloaded ahead of the `n` and `10n` calls made since.
fn reloaded() -> ExitCode {
    let (n, m) = (1, 10);
    let ahead = |count: u32| kernel::Untaken::new(count).reloaded();
    let (small, large) = (ahead(n), ahead(m));
    println!(
        "{}",
        gate(
            "S5",
            "reloaded carried first",
            "a reset carries the reloaded call ahead of the calls made since",
            (u64::from(n), u64::from(m)),
            (u64::from(small), u64::from(large)),
            "= 1",
            small && large,
        )
    );
    if small && large {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("sealer") => lines(sealer::run()),
        Some("layouts") => sealer::layouts::run(&args[1..]),
        Some("urls") => lines(urls()),
        Some("rejoins") => rejoins(),
        Some("reloaded") => reloaded(),
        Some("auth") => auth::auth(&args[1..]),
        Some("sign") => sign::run(&args[1..]),
        Some("keystrokes") => keystrokes::run(&args[1..]),
        Some("bounded") => bounded::run(&args[1..]),
        Some("inserts") => bounded::inserts(&args[1..]),
        Some("exhausted") => exhausted::run(&args[1..]),
        Some("spaced") => paired::spaced::run(&args[1..]),
        Some("created") => paired::created::run(&args[1..]),
        Some("followed") => paired::followed::run(&args[1..]),
        Some("oracle") => paired::oracle::run(&args[1..]),
        Some("answers") => paired::answers::run(&args[1..]),
        Some("left") => paired::left::run(&args[1..]),
        Some("parked") => paired::parked::run(&args[1..]),
        Some("keyed") => paired::keyed::run(&args[1..]),
        Some("lost") => paired::lost::run(&args[1..]),
        Some("stored") => paired::stored::run(&args[1..]),
        Some("laid") => paired::laid::run(&args[1..]),
        Some("closed") => paired::closed::run(&args[1..]),
        Some("dormant") => paired::dormant::run(&args[1..]),
        Some("reopened") => paired::reopened::run(&args[1..]),
        Some("audiences") => paired::audiences::run(&args[1..]),
        Some("looked") => paired::looked::run(&args[1..]),
        Some("recovered") => paired::recovered::run(&args[1..]),
        Some("restored") => paired::restored::run(&args[1..]),
        Some("pushed") => pushed::run(&args[1..]),
        Some("queried") => queried::run(&args[1..]),
        Some("answered") => answered::run(&args[1..]),
        Some("searched") => searched::run(&args[1..]),
        Some("sized") => sized::run(&args[1..]),
        Some("watched") => watched::run(&args[1..]),
        Some("fielded") => fielded::run(),
        Some("held") => held::run(),
        Some("inserted") => inserted::run(),
        Some("withheld") => withheld::run(&args[1..]),
        Some("tick") => tick::run(),
        Some("host") => host::run(),
        _ => {
            eprintln!(
                "usage: bench-core scale sealer | layouts | urls | rejoins | reloaded | auth | sign | keystrokes | bounded | exhausted | spaced | created | followed | oracle | answers | pushed | queried | answered | searched | watched | withheld | fielded | held | inserted | tick | host"
            );
            ExitCode::FAILURE
        }
    }
}
