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
//! - `foreseen <pack> <socket> [dir]`: records whose reads near Convex's limit of bytes read, each
//!   that a device accepted run by the deployment (`foreseen.rs`).
//! - `handed <pack> <socket> [dir]`: a nested call handed index ranges makes as many as plain
//!   Convex lets it, on a device and on the deployment (`handed.rs`).
//! - `exhausted <pack> [dir]`: a mutation whose handler holds past Convex's function memory limit
//!   answers `limitExceeded` with Convex's text and writes nothing (`exhausted.rs`).
//! - `downed <notes pack> <socket> [dir]`: what one link-down and a room's creation cost a device
//!   holding 300 and 3000 rooms, and the rooms a landing visits at 30 and 300
//!   (`paired/downed.rs`).
//! - `created <notes pack> <socket> [dir]`: a new page of the notes demo resolves on its device
//!   and its view opens from it, before the deployment answers (`paired/created.rs`).
//! - `spaced <notes pack> <socket> [dir]`: what one keystroke's push and settle cost the deployment
//!   when two members of one notes-demo space type into one page's blocks, at queue depths 1, 19
//!   and 1,000 (`paired/spaced.rs`).
//! - `answers <pack> <socket> [dir]`: the component calls and documents a held page's answer of
//!   plain rows makes, untouched and rendered by its account scope (`paired/answers.rs`).
//! - `carried <pack> <socket> [dir]`: a call the deployment decides, carried across an emptying of
//!   its device's store while another member writes the same field (`paired/carried.rs`).
//! - `crossed <pack> <socket> [dir]`: a sealed call waiting on keys, put back after a relaunch, a
//!   lay again in another partition and an emptying (`paired/crossed.rs`).
//! - `dormant <pack> <socket> [dir]`: a reopened query's answers while a row it reads is held only
//!   by a dormant page or a page roused and not yet answered, and a page array's answer
//!   (`paired/dormant.rs`).
//! - `withheld <pack> <socket> [dir]`: a boolean over a row its query never returns names the row
//!   in no frame the deployment sends (`withheld.rs`).
//! - `revised <pack> [dir]`: what a device's run of a page of 100 and 1,000 revisions allocates
//!   in its engine a revision (`revised.rs`).
//! - `walked <pack> [dir]`: what a device's run of a page of 100 and 1,000 stored rows allocates in
//!   its engine a byte of the page (`walked.rs`).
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
//! - `repacked <pack> [dir]`: the writes a store lacks once a second pack, its schema changed, serves
//!   the instance the first served (`repacked.rs`).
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
mod foreseen;
mod handed;
mod heavy;
mod host;
mod keysload;
mod keystrokes;
mod landed;
mod paired;
mod pushed;
mod queried;
mod repacked;
mod revised;
mod rewound;
mod sealer;
mod searched;
mod sign;
mod sized;
mod tick;
mod walked;
mod watched;
mod withheld;

use std::path::PathBuf;
use std::process::ExitCode;

use bench_driver::scale::driver;
use bench_store::scale::store;
use bench_trace::{flat, gate, linear, lines, none, one, within};

/// A scale gate's red the integrator listed in `packages/embedded/bench/oracle/reds/` (a row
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
        let rows = serde_json::from_str::<serde_json::Value>(bench_trace::REDS)
            .map_err(|error| format!("bench/oracle/reds/: {error}"))?;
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
            .ok_or_else(|| format!("bench/oracle/reds/: {item} {gate} lacks growth or owner"))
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

/// A run's own directory under the one its caller names, else the harness's.
fn scratch(dir: Option<&String>, name: &str) -> PathBuf {
    dir.map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    )
    .join(format!("{name}-{}", std::process::id()))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("sealer") => lines(sealer::run()),
        Some("layouts") => sealer::layouts::run(&args[1..]),
        Some("rejoins") => rejoins(),
        Some("auth") => auth::auth(&args[1..]),
        Some("sign") => sign::run(&args[1..]),
        Some("repacked") => repacked::run(&args[1..]),
        Some("keystrokes") => keystrokes::run(&args[1..]),
        Some("bounded") => bounded::run(&args[1..]),
        Some("inserts") => bounded::inserts(&args[1..]),
        Some("exhausted") => exhausted::run(&args[1..]),
        Some("spaced") => paired::spaced::run(&args[1..]),
        Some("downed") => paired::downed::run(&args[1..]),
        Some("devices") => paired::devices::run(&args[1..]),
        Some("reserved") => paired::reserved::run(&args[1..]),
        Some("known") => paired::known::run(&args[1..]),
        Some("kept") => paired::kept::run(&args[1..]),
        Some("unopened") => paired::unopened::run(&args[1..]),
        Some("created") => paired::created::run(&args[1..]),
        Some("owned") => paired::owned::run(&args[1..]),
        Some("outboxed") => paired::outboxed::run(&args[1..]),
        Some("followed") => paired::followed::run(&args[1..]),
        Some("oracle") => paired::oracle::run(&args[1..]),
        Some("answers") => paired::answers::run(&args[1..]),
        Some("left") => paired::left::run(&args[1..]),
        Some("parked") => paired::parked::run(&args[1..]),
        Some("founded") => paired::founded::run(&args[1..]),
        Some("belated") => paired::belated::run(&args[1..]),
        Some("undone") => paired::undone::run(&args[1..]),
        Some("unseated") => paired::unseated::run(&args[1..]),
        Some("rejoined") => paired::rejoined::run(&args[1..]),
        Some("unfiled") => paired::unfiled::run(&args[1..]),
        Some("keyed") => paired::keyed::run(&args[1..]),
        Some("lost") => paired::lost::run(&args[1..]),
        Some("moved") => paired::moved::run(&args[1..]),
        Some("stored") => paired::stored::run(&args[1..]),
        Some("terminal") => paired::terminal::run(&args[1..]),
        Some("removed") => paired::removed::run(&args[1..]),
        Some("laid") => paired::laid::run(&args[1..]),
        Some("quoted") => paired::quoted::run(&args[1..]),
        Some("resealed") => paired::resealed::run(&args[1..]),
        Some("closed") => paired::closed::run(&args[1..]),
        Some("mismatched") => paired::mismatched::run(&args[1..]),
        Some("naming") => paired::naming::run(&args[1..]),
        Some("unmade") => paired::unmade::run(&args[1..]),
        Some("mistaken") => paired::mistaken::run(&args[1..]),
        Some("dormant") => paired::dormant::run(&args[1..]),
        Some("carried") => paired::carried::run(&args[1..]),
        Some("crossed") => paired::crossed::run(&args[1..]),
        Some("reopened") => paired::reopened::run(&args[1..]),
        Some("resident") => paired::resident::run(&args[1..]),
        Some("audiences") => paired::audiences::run(&args[1..]),
        Some("borne") => paired::borne::run(&args[1..]),
        Some("ordered") => paired::ordered::run(&args[1..]),
        Some("authored") => paired::authored::run(&args[1..]),
        Some("tampered") => paired::tampered::run(&args[1..]),
        Some("reseated") => paired::reseated::run(&args[1..]),
        Some("stale") => paired::stale::run(&args[1..]),
        Some("refenced") => paired::refenced::run(&args[1..]),
        Some("reached") => paired::reached::run(&args[1..]),
        Some("rewound") => rewound::run(),
        Some("looked") => paired::looked::run(&args[1..]),
        Some("built") => paired::built::run(&args[1..]),
        Some("crowded") => paired::crowded::run(&args[1..]),
        Some("guessed") => paired::guessed::run(&args[1..]),
        Some("late") => paired::late::run(&args[1..]),
        Some("linked") => paired::linked::run(&args[1..]),
        Some("swung") => paired::swung::run(&args[1..]),
        Some("aliased") => paired::aliased::run(&args[1..]),
        Some("saved") => paired::saved::run(&args[1..]),
        Some("overlaid") => paired::overlaid::run(&args[1..]),
        Some("repointed") => paired::repointed::run(&args[1..]),
        Some("spelled") => paired::spelled::run(&args[1..]),
        Some("trailed") => paired::trailed::run(&args[1..]),
        Some("based") => paired::based::run(&args[1..]),
        Some("twice") => paired::twice::run(&args[1..]),
        Some("scrolled") => paired::scrolled::run(&args[1..]),
        Some("grown") => paired::grown::run(&args[1..]),
        Some("recovered") => paired::recovered::run(&args[1..]),
        Some("restored") => paired::restored::run(&args[1..]),
        Some("copied") => paired::copied::run(&args[1..]),
        Some("sessioned") => paired::sessioned::run(&args[1..]),
        Some("pushed") => pushed::run(&args[1..]),
        Some("queried") => queried::run(&args[1..]),
        Some("answered") => answered::run(&args[1..]),
        Some("searched") => searched::run(&args[1..]),
        Some("foreseen") => foreseen::run(&args[1..]),
        Some("handed") => handed::run(&args[1..]),
        Some("sized") => sized::run(&args[1..]),
        Some("watched") => watched::run(&args[1..]),
        Some("withheld") => withheld::run(&args[1..]),
        Some("revised") => revised::run(&args[1..]),
        Some("walked") => walked::run(&args[1..]),
        Some("tick") => tick::run(),
        Some("host") => host::run(),
        _ => {
            eprintln!(
                "usage: bench-core scale sealer | layouts | rejoins | auth | sign | repacked | keystrokes | bounded | inserts | exhausted | grown | spaced | downed | devices | reserved | known | created | followed | scrolled | oracle | answers | left | parked | keyed | lost | stored | laid | quoted | closed | mismatched | naming | unmade | mistaken | dormant | carried | crossed | reopened | audiences | borne | ordered | authored | tampered | reseated | stale | refenced | reached | looked | recovered | restored | pushed | queried | answered | searched | sized | foreseen | handed | watched | withheld | revised | walked | undone | unseated | belated | tick | host"
            );
            ExitCode::FAILURE
        }
    }
}
