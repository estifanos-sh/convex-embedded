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

use std::path::{Path, PathBuf};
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

/// A run's own directory, removed as the run ends.
struct Scratch(PathBuf);

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A run's own directory under the one its caller names, else the harness's.
fn scratch(dir: Option<&String>, name: &str) -> Scratch {
    let parent = dir.map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    Scratch(parent.join(format!("{name}-{}", std::process::id())))
}

/// What runs one measure over the arguments after its name.
type Measure = fn(&[String]) -> ExitCode;

/// Each measure under the name `run` takes it by.
const MEASURES: &[(&str, Measure)] = &[
    ("sealer", |_| lines(sealer::run())),
    ("layouts", sealer::layouts::run),
    ("rejoins", |_| rejoins()),
    ("auth", auth::auth),
    ("sign", sign::run),
    ("repacked", repacked::run),
    ("keystrokes", keystrokes::run),
    ("bounded", bounded::run),
    ("inserts", bounded::inserts),
    ("exhausted", exhausted::run),
    ("spaced", paired::spaced::run),
    ("downed", paired::downed::run),
    ("devices", paired::devices::run),
    ("reserved", paired::reserved::run),
    ("known", paired::known::run),
    ("kept", paired::kept::run),
    ("unopened", paired::unopened::run),
    ("created", paired::created::run),
    ("owned", paired::owned::run),
    ("outboxed", paired::outboxed::run),
    ("followed", paired::followed::run),
    ("oracle", paired::oracle::run),
    ("answers", paired::answers::run),
    ("left", paired::left::run),
    ("parked", paired::parked::run),
    ("founded", paired::founded::run),
    ("belated", paired::belated::run),
    ("undone", paired::undone::run),
    ("unseated", paired::unseated::run),
    ("aged", paired::aged::run),
    ("rejoined", paired::rejoined::run),
    ("unfiled", paired::unfiled::run),
    ("keyed", paired::keyed::run),
    ("lost", paired::lost::run),
    ("moved", paired::moved::run),
    ("stored", paired::stored::run),
    ("terminal", paired::terminal::run),
    ("removed", paired::removed::run),
    ("laid", paired::laid::run),
    ("quoted", paired::quoted::run),
    ("resealed", paired::resealed::run),
    ("closed", paired::closed::run),
    ("mismatched", paired::mismatched::run),
    ("naming", paired::naming::run),
    ("unmade", paired::unmade::run),
    ("mistaken", paired::mistaken::run),
    ("dormant", paired::dormant::run),
    ("carried", paired::carried::run),
    ("crossed", paired::crossed::run),
    ("reopened", paired::reopened::run),
    ("resident", paired::resident::run),
    ("audiences", paired::audiences::run),
    ("borne", paired::borne::run),
    ("ordered", paired::ordered::run),
    ("handled", paired::handled::run),
    ("authored", paired::authored::run),
    ("tampered", paired::tampered::run),
    ("reseated", paired::reseated::run),
    ("stale", paired::stale::run),
    ("refenced", paired::refenced::run),
    ("reached", paired::reached::run),
    ("renamed", paired::renamed::run),
    ("rewound", |_| rewound::run()),
    ("looked", paired::looked::run),
    ("misplaced", paired::misplaced::run),
    ("built", paired::built::run),
    ("crowded", paired::crowded::run),
    ("guessed", paired::guessed::run),
    ("cleared", paired::cleared::run),
    ("sown", paired::sown::run),
    ("late", paired::late::run),
    ("linked", paired::linked::run),
    ("swung", paired::swung::run),
    ("taken", paired::taken::run),
    ("aliased", paired::aliased::run),
    ("saved", paired::saved::run),
    ("overlaid", paired::overlaid::run),
    ("repointed", paired::repointed::run),
    ("spelled", paired::spelled::run),
    ("trailed", paired::trailed::run),
    ("based", paired::based::run),
    ("twice", paired::twice::run),
    ("scrolled", paired::scrolled::run),
    ("grown", paired::grown::run),
    ("recovered", paired::recovered::run),
    ("restored", paired::restored::run),
    ("copied", paired::copied::run),
    ("sessioned", paired::sessioned::run),
    ("pushed", pushed::run),
    ("queried", queried::run),
    ("answered", answered::run),
    ("searched", searched::run),
    ("foreseen", foreseen::run),
    ("handed", handed::run),
    ("sized", sized::run),
    ("watched", watched::run),
    ("withheld", withheld::run),
    ("revised", revised::run),
    ("walked", walked::run),
    ("tick", |_| tick::run()),
    ("host", |_| host::run()),
];

pub(crate) fn run(args: &[String]) -> ExitCode {
    let found = args.split_first().and_then(|(asked, rest)| {
        let (_, measure) = MEASURES.iter().find(|(name, _)| name == asked)?;
        Some(measure(rest))
    });
    found.unwrap_or_else(|| {
        let usage: Vec<&str> = MEASURES.iter().map(|(name, _)| *name).collect();
        eprintln!("usage: bench-core scale {}", usage.join(" | "));
        ExitCode::FAILURE
    })
}
