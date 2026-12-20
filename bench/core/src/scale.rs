//! The core's gates over an application's pack, each counted at `n` and `10n` and printed as the
//! `gate` lines `packages/embedded/bench/run.ts --race scale` reads:
//!
//! - `tick`: the bytes and allocations of a replication turn's `tick` effect as rows change
//!   (`tick.rs`);
//! - `host`: the allocations of a native host loop reading one turn's effects as their number and
//!   their answers grow (`host.rs`);
//! - `device <pack>`: the core's waiting watches and hosted calls (`device.rs`, the `device`
//!   feature), a rewritten result's holders (`rewritten.rs`), a copy answered over rows deleted
//!   offline (`slotted.rs`), and its reopen of an ended store
//!   (`reopen.rs`).
//! - `deleted <pack> [dir]`: a store's list once the deployment deleted all but a few of its rows,
//!   reopened, and what the reopen costs (`deleted.rs`, the `device` feature).
//! - `unheld <pack> [dir]`: watches of a returned row written offline, refused or answered
//!   (`unheld.rs`; docs/spec/queries/watches.yaml, Unreturned).
//! - `checked <pack> <socket> [dir]`: replicated mutations called offline behind a check of a row
//!   the device does not hold, answered by the device or by the deployment (`checked.rs`;
//!   docs/spec/mutations/online.yaml, Offline).
//! - `withheld <pack> <socket> [dir]`: watches of a result with a withheld member through an
//!   offline write, a reopen and the deployment's answer (`withheld.rs`;
//!   docs/spec/queries/watches.yaml, Unreturned).
//! - `auth <pack>`: what one `setAuth` costs the core with `n` watches open (`auth.rs`, the
//!   `device` feature).
//! - `keystrokes <pack> [dir]`: what a keystroke into a row of a long list costs while every page of
//!   the list is watched (`keystrokes.rs`, the `device` feature).
//! - `slid <pack> [dir]`: a watch sliding over the rows the device wrote (`slid.rs`, `device`).
//! - `entered <pack> [dir]`: what a session files into the partition it is bound to before its
//!   identity answers, from the core's own start, a refused token and a kept one, and the
//!   deployment's own mutations it sends under a mismatch and after a failed token fetch, in call order
//!   (`entered.rs`, the `device` feature).
//! - `cleared [dir]`: a clear of a partition whose push is on the wire, its answer lost, then
//!   another identity's session or a reopen: the replicas the push goes under and the rotation
//!   once it is answered (`cleared.rs`, the `device` feature).
//! - `failover [dir]`: what a leader change costs the new leader's core with `n` workers and `k`
//!   mutations in flight, and the walk of its races (`failover.rs`, the `device` feature).
//! - `connected <pack> [dir]`: a session unopened after its first failed open stays
//!   connected (`connected.rs`, the `device` feature).
//! - `caught <pack> [dir]`: a mutation whose handler caught a failed read commits nothing
//!   (`caught.rs`, the `device` feature).
//! - `exhausted <pack> [dir]`: a mutation whose handler holds past Convex's function memory limit
//!   answers `limitExceeded` with Convex's text and writes nothing (`exhausted.rs`).
//! - `owed <pack> [dir]`: a throwing scheduled job's turns with each of their transactions failed
//!   once: the store stands and the job is settled (`owed.rs`, the `device` feature).
//! - `carry <pack> [dir]`: a page's writes across its leader's death at every step of a carry,
//!   (`carry.rs`, the `device` feature).
//! - `decided <pack> [dir]`: replicated mutations throwing offline while `keys.state` loads, each
//!   waiting for the deployment behind an idle core and settled as the device's own once
//!   replication stops (`decided.rs`, the `device` feature).
//! - `paired <pack> <socket> [dir]`: two principals' devices sharing one room end to end, over
//!   the same deployment and links played in process (`paired.rs`).
//! - `demoted <notes pack> <socket> [dir]`: a role change the deployment refuses, made offline by
//!   a member it had demoted, shows on the notes demo's Members sheet (`paired/demoted.rs`).
//! - `purged <notes pack> <socket> [dir]`: a refused purge of the notes demo's page keeps its
//!   `rejected` revision on its device (`paired/purged.rs`).
//! - `created <notes pack> <socket> [dir]`: a new page of the notes demo resolves on its device
//!   and its view opens from it, before the deployment answers (`paired/created.rs`).
//! - `spaced <notes pack> <socket> [dir]`: what one keystroke's push and settle cost the deployment
//!   when two members of one notes-demo space type into one page's blocks, at queue depths 1, 19
//!   and 1,000 (`paired/spaced.rs`).
//! - `answers <pack> <socket> [dir]`: the component calls and documents a held page's answer of
//!   plain rows makes, untouched and rendered by its account scope (`paired/answers.rs`).
//! - `heavy <pack> <socket> [dir]`: a hosted watch over the rows the device wrote, answered by the
//!   bench application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! - `devtools <pack> <socket> [dir]`: the devtools' row editor over a replicated row, offline then
//!   answered by the same deployment (`devtools.rs`).
//! - `rejected <pack> <socket> [dir]`: a write the same deployment refuses on rows its push
//!   inserted, rolled back to the deployment's answer (`rejected.rs`).
//! - `mixed <pack> <socket> [seeds] [dir]`: seeded pushes mixing inserts, edits, deletes and
//!   refused writes, settled to the same deployment's rows, each refusal kept (`mixed.rs`).
//! - `savepoint <pack> <socket> [dir]`: the `revisions` check's save over the same deployment, each
//!   wait that never ends named (`savepoint.rs`).
//! - `reversed <pack> <socket> [dir]`: the `joined` check's two revisions of one record, which the
//!   same deployment's run takes in the device's order or the other, read offline once it applies
//!   (`reversed.rs`).
//! - `papers <pack> <socket> [seeds | from-to | grow <seed>] [inserts] [dir]`: blocks inserted
//!   online one after another into a nested list the same deployment re-keys as they land, and
//!   with `grow` the pulls' documents read per run at `inserts` and ten times as many
//!   (`papers.rs`).
//! - `parity <pack> <socket> [dir]`: the `parity` check's collect of the rows the device wrote,
//!   counted online by the same deployment, offline while held and once dropped (`parity.rs`).
//! - `parts <pack> <socket> [dir]`: a list near a Convex document's bytes rewritten whole, the
//!   same deployment's row showing the last rewrite, a device behind it returning (`parts.rs`).
//! - `joins <pack> <socket> [dir]`: a join's rows spliced in beside its keys, nested, rebuilt on
//!   the device as the same deployment answers them, on open and after one-row writes (`joins.rs`).
//! - `keeps <pack> <socket> [dir]`: the `ceiling` check's `keeps` create and restore ceilings
//!   searched over the same deployment, replication idle after each push (`keeps.rs`).
//! - `parented <pack> <socket> [dir]`: the `ceiling` check's `keeps parented` at one call and at
//!   16 over the same deployment: what the device adds per call past the replay (`keeps.rs`).
//! - `roomless <pack> <socket> [dir]`: a later nested call starting with no room for its module's
//!   context, refused typed by the same deployment and the device, never closing (`roomless.rs`).
//! - `ended <pack> <socket> [dir]`: replication ended for good by a stub's untyped failure while
//!   calls and watches wait on the deployment, each answered that failure (`ended.rs`).
//! - `closed <pack> <socket> [dir]`: a record whose replay loses the deployment's transaction,
//!   which closes the socket with a limit's code, refused once and never sent again (`closed.rs`).
//! - `overrun <pack> <socket> [dir]`: a forwarded call whose run crosses a Convex limit, typed or
//!   by a lost transaction's close, answered once and never sent again, the device's write after it
//!   applied (`overrun.rs`).
//! - `collected <pack> <socket> [dir]`: a held field's writes ended by its row's delete, before,
//!   between and after the device's push, over the same deployment (`collected.rs`).
//! - `seeded <pack> <socket> [dir]`: the held fields of rows a device inserts, folded by later
//!   pushes from the row, over the same deployment (`seeded.rs`).
//! - `archived <pack> <socket> [dir]`: the `held` check's archives: writes on notes moved off the
//!   device's page fold in their push, the refused one archived once as a `rejected` revision
//!   (`archived.rs`).
//! - `restored <pack> <socket> [dir]`: the `revisions` check's restore beside a concurrent append
//!   and its refused write's restore (`restored.rs`).
//! - `spread <pack> <socket> [dir]`: the `spread` check's first device, a child placed offline
//!   by a device action beside keystrokes, over the same deployment (`spread.rs`).
//! - `agreed <pack> <socket> [dir]`: one change's answers land together, and a read never
//!   predates the device's own write (`agreed.rs`).
//! - `refiled <pack> <socket> [dir]`: the `stored` check's held page stage, splits refused, left
//!   unwritten, forwarded and applied, each block the device minted leaving the outline by that id
//!   and the forwarded one named by the deployment's (`refiled.rs`).
//! - `pushed <pack> <socket> [dir]`: what one keystroke's push costs the deployment at queue depths
//!   1, 19 and 1,000: its component calls, documents and write conflicts (`pushed.rs`).
//! - `queried <pack> <socket> [dir]`: the query-set frames an online keystroke into a held note
//!   and a reconnect with 19 queued send (`queried.rs`).
//! - `interpreted <pack> <socket> [rounds] [dir]`: five operations' work split between handler,
//!   shim, crossings and store, for callgrind and the `tally` feature (`interpreted.rs`).
//! - `resent <pack> <socket> [dir]`: the `blocks` check's typing offline, its push's answer lost
//!   with its socket and the call sent again, each record answered from its receipt (`resent.rs`).
//! - `child <pack> <socket> [dir]`: the `settled` check's `child minted` stage: a parent created,
//!   approved and noted offline by its minted id, reopened, then raised; the note lands under the
//!   parent's hosted id (`child.rs`).
//! - `answered <pack> <socket> [dir]`: one call of many pushes typed offline into one held text,
//!   the bytes of the views their answers render, linear in the pushes (`answered.rs`).
//! - `burst <pack> <socket> [dir]`: keystrokes typed online while a backlog drains, each settled
//!   in the turn that takes it (`burst.rs`).
//! - `split <pack> <socket> [dir]`: Enter inside a line typed into a row the device inserted, live
//!   and across a relaunch, over the same deployment (`split.rs`).
//! - `unread <pack> <socket> [dir]`: an offline write on a held field no write had started, which
//!   another client then starts, over the same deployment (`unread.rs`).
//! - `removed <pack> <socket> [dir]`: a held text another client removes after the device's write
//!   of it folded, shown with no key on the device, and the device's later run of that row
//!   pushing no presence op, over the same deployment (`removed.rs`).
//! - `keystroke <pack> <socket> [seeds] [dir]`: the `kinds-typed` keystroke, `kinds:edit` run by the
//!   device and hosted by another client over one row, each `_id` the device's run read writable
//!   (`keystroke.rs`).
//! - `lazy <pack> <socket> [dir]`: the subscription runs a keystroke into a body a held list never
//!   reads makes, and a push of another table beside it, over the same deployment (`lazy.rs`).
//! - `structured <pack> <socket> [seeds] [dir]`: the `structured` check's seeded cases, 2 to 4
//!   device cores on one deployment, each converging on the deployment's sheet (`structured.rs`).
//! - `shared <pack> <socket> [keystrokes] [dir]`: the `shared-plain` check's two devices, one
//!   offline while both write one plain field, landing every keystroke of both (`shared.rs`).
//! - `first <pack> <socket> [dir]`: a hosted watch added on a core's first connection, opened and
//!   handed the same deployment's rows (`first.rs`).
//! - `denied <pack> <socket> [dir] [case]`: the device's answered writes a reset cleared untold (two
//!   wedged held texts and a wedged rich text) each kept `rejected` and nothing more, learned idle online, across a reopen before the identity answer, across a crash that
//!   retired their writer, across a rotation while the identity read stood, across a rotation
//!   that retired their writer, and across a reopen or a sealing answer that found a retired
//!   writer only held texts hold (`denied.rs`).
//! - `idle <pack> <socket> [dir]`: the `idle` check's `rows` stage, a watched read's change reading
//!   idle only once the `rows` read it owes is subscribed again, its frames answered before the
//!   next change or crossing it (`idle.rs`).
//! - `received <pack> <socket> [dir]`: the `carry-plain` check's device that only receives,
//!   holding every block another device placed offline and pushed on its return (`received.rs`).
//! - `foreign <pack> <socket> [dir]`: a store meeting another epoch of the deployment's state,
//!   reopened with no `closed` status, its unsent write settled on the new state (`foreign.rs`).
//! - `epochs <pack> <socket> [dir]`: a device whose reopen for another epoch cannot empty its store
//!   learns the epoch from its identity read on the reconnect, written or not, and every call after
//!   answers `EMBEDDED_STORE_ENDED` (`epochs.rs`, the live `epochs` check's `failed` stage).
//! - `stood <pack> <socket> [dir]`: a device open across a reset an import began under it, its
//!   write made during the reset settled however late its refusal arrives (`stood.rs`).
//! - `owned <pack> [dir]`: hosted watches first opened over the device's own write, before the
//!   deployment's copy lands (`owned.rs`).
//! - `fielded`: what the meter predicts a record's replay reads over the rows its fields name
//!   (`fielded.rs`).
//! - `held`: what the meter predicts a record's replay spends over the held fields it writes,
//!   against what a cloud deployment counted for one (`held.rs`).
//! - `inserted`: what the meter predicts a record's replay writes over the rows it inserts of a
//!   table no collaborative value names, against plain Convex's row each (`inserted.rs`).
//! - `written <pack> <socket> [dir]`: the `ceiling` check's bytes and rows ceilings searched over
//!   the same deployment, past Convex's documents and bytes written (`written.rs`).
//! - `bounded <pack> [dir]`: whether that process's resident footprint plateaus as the store
//!   grows from 1,000 to 100,000 rows under the same watches (`bounded.rs`).
//! - `sign <pack> [dir]`: the core's install of a signed pack, its refusals of a changed, unsigned
//!   or foreign one, and what verifying costs (`sign.rs`, the `device` feature).

mod agreed;
mod answered;
mod archived;
mod auth;
mod born;
mod bounded;
mod burst;
mod carried;
mod carry;
mod caught;
mod ceiling;
mod checked;
mod child;
mod cleared;
mod closed;
mod collected;
mod connected;
mod decided;
mod deleted;
mod denied;
mod device;
mod devtools;
mod dormant;
pub(crate) mod edited;
mod ended;
mod entered;
mod epochs;
mod exhausted;
mod failover;
mod fielded;
mod first;
mod foreign;
mod forwarded;
mod found;
mod fresh;
mod heavy;
mod held;
mod host;
mod idle;
mod inserted;
mod interpreted;
mod joins;
mod keeps;
mod keysload;
mod keystroke;
mod keystrokes;
mod lazy;
mod localized;
mod masked;
mod members;
mod mixed;
mod overrun;
mod owed;
mod owned;
mod paired;
mod papers;
mod parity;
mod parts;
mod pushed;
mod queried;
mod queued;
mod received;
mod refiled;
mod refused;
mod rejected;
mod removed;
mod reopen;
mod resent;
mod restored;
mod retitled;
mod reversed;
mod revised;
mod rewritten;
mod rolled;
mod roomless;
mod runs;
mod saved;
mod savepoint;
mod scheduled;
mod sealer;
mod searched;
mod seeded;
mod shared;
mod siblings;
mod sign;
mod signed;
mod slid;
mod slotted;
mod split;
mod spread;
mod stand;
mod stood;
mod structured;
mod taken;
mod tick;
mod unheld;
mod unread;
mod watched;
mod withheld;
mod written;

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

#[expect(clippy::too_many_lines, reason = "one arm a scale row")]
pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("sealer") => lines(sealer::run()),
        Some("urls") => lines(urls()),
        Some("rooms") => lines(sealer::rooms()),
        Some("device") => device::run(&args[1..]),
        Some("retained") => device::retained(&args[1..]),
        Some("waiters") => {
            if device::waiter_laws(20) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("deleted") => deleted::run(&args[1..]),
        Some("dormant") => dormant::run(&args[1..]),
        Some("unheld") => unheld::run(&args[1..]),
        Some("withheld") => withheld::run(&args[1..]),
        Some("checked") => checked::run(&args[1..]),
        Some("revised") => revised::run(&args[1..]),
        Some("reversed") => reversed::run(&args[1..]),
        Some("rolled") => rolled::run_alone(&args[1..]),
        Some("auth") => auth::auth(&args[1..]),
        Some("failover") => failover::run(&args[1..]),
        Some("carry") => carry::run(&args[1..]),
        Some("decided") => decided::run(&args[1..]),
        Some("ceiling") => ceiling::run(&args[1..]),
        Some("schedule") => scheduled::run(&args[1..]),
        Some("sign") => sign::run(&args[1..]),
        Some("fresh") => fresh::run(&args[1..]),
        Some("keystrokes") => keystrokes::run(&args[1..]),
        Some("queued") => queued::run(&args[1..]),
        Some("bounded") => bounded::run(&args[1..]),
        Some("taken") => taken::run(&args[1..]),
        Some("slid") => slid::run(&args[1..]),
        Some("keysload") => keysload::run(&args[1..]),
        Some("handled") => sealer::handled::run(&args[1..]),
        Some("layouts") => sealer::layouts::run(&args[1..]),
        Some("members") => members::run(&args[1..]),
        Some("owed") => owed::run(&args[1..]),
        Some("connected") => connected::run(&args[1..]),
        Some("caught") => caught::run(&args[1..]),
        Some("exhausted") => exhausted::run(&args[1..]),
        Some("checked-span") => checked::span_run(&args[1..]),
        Some("owned") => owned::run(&args[1..]),
        Some("paired") => paired::run(&args[1..]),
        Some("spaced") => paired::spaced::run(&args[1..]),
        Some("demoted") => paired::demoted::run(&args[1..]),
        Some("purged") => paired::purged::run(&args[1..]),
        Some("created") => paired::created::run(&args[1..]),
        Some("followed") => paired::followed::run(&args[1..]),
        Some("oracle") => paired::oracle::run(&args[1..]),
        Some("answers") => paired::answers::run(&args[1..]),
        Some("heavy") => heavy::run(&args[1..]),
        Some("devtools") => devtools::run(&args[1..]),
        Some("rejected") => rejected::run(&args[1..]),
        Some("mixed") => mixed::run(&args[1..]),
        Some("savepoint") => savepoint::run(&args[1..]),
        Some("papers") => papers::run(&args[1..]),
        Some("parts") => parts::run(&args[1..]),
        Some("joins") => joins::run(&args[1..]),
        Some("keeps") => keeps::run(&args[1..]),
        Some("parented") => keeps::parented(&args[1..]),
        Some("undercount") => keeps::undercount(&args[1..]),
        Some("roomless") => roomless::run(&args[1..]),
        Some("ended") => ended::run(&args[1..]),
        Some("closed") => closed::run(&args[1..]),
        Some("closed-core") => reopen::closed_run(&args[1..]),
        Some("overrun") => overrun::run(&args[1..]),
        Some("parity") => parity::run(&args[1..]),
        Some("first") => first::run(&args[1..]),
        Some("idle") => idle::run(&args[1..]),
        Some("received") => received::run(&args[1..]),
        Some("foreign") => foreign::run(&args[1..]),
        Some("stood") => stood::run(&args[1..]),
        Some("denied") => denied::run(&args[1..]),
        Some("epochs") => epochs::run(&args[1..]),
        Some("forwarded") => forwarded::run(&args[1..]),
        Some("collected") => collected::run(&args[1..]),
        Some("retitled") => retitled::run(&args[1..]),
        Some("seeded") => seeded::run(&args[1..]),
        Some("born") => born::run(&args[1..]),
        Some("signed") => signed::run(&args[1..]),
        Some("archived") => archived::run(&args[1..]),
        Some("restored") => restored::run(&args[1..]),
        Some("spread") => spread::run(&args[1..]),
        Some("refiled") => refiled::run(&args[1..]),
        Some("agreed") => agreed::run(&args[1..]),
        Some("resent") => resent::run(&args[1..]),
        Some("pushed") => pushed::run(&args[1..]),
        Some("queried") => queried::run(&args[1..]),
        Some("interpreted") => interpreted::run(&args[1..]),
        Some("child") => child::run(&args[1..]),
        Some("unread") => unread::run(&args[1..]),
        Some("split") => split::run(&args[1..]),
        Some("answered") => answered::run(&args[1..]),
        Some("burst") => burst::run(&args[1..]),
        Some("removed") => removed::run(&args[1..]),
        Some("keystroke") => keystroke::run(&args[1..]),
        Some("lazy") => lazy::run(&args[1..]),
        Some("refused") => refused::run(&args[1..]),
        Some("structured") => structured::run(&args[1..]),
        Some("shared") => shared::run(&args[1..]),
        Some("found") => found::run(&args[1..]),
        Some("searched") => searched::run(&args[1..]),
        Some("watched") => watched::run(&args[1..]),
        Some("stand") => stand::run(&args[1..]),
        Some("cleared") => cleared::run(&args[1..]),
        Some("masked") => masked::run(&args[1..]),
        Some("entered") => entered::run(&args[1..]),
        Some("fielded") => fielded::run(),
        Some("held") => held::run(),
        Some("inserted") => inserted::run(),
        Some("written") => written::run(&args[1..]),
        Some("tick") => tick::run(),
        Some("host") => host::run(),
        _ => {
            eprintln!(
                "usage: bench-core scale sealer | device | retained | deleted | dormant | unheld | withheld | checked | revised | rolled | auth | failover | carry | schedule | sign | fresh | typing | bounded | taken | slid | keysload | handled | layouts | members | owed | connected | caught | exhausted | checked-span | owned | paired | spaced | demoted | purged | answers | heavy | devtools | rejected | mixed | savepoint | reversed | papers | parity | parts | joins | keeps | parented | roomless | ended | closed | closed-core | overrun | first | idle | received | foreign | denied | epochs | standing | forwarded | collected | seeded | archived | restored | spread | refiled | agreed | resent | pushed | child | unread | answered | removed | keystroke | lazy | refused | structured | shared | found | searched | watched | stand | cleared | masked | entered | fielded | held | inserted | written | tick | host"
            );
            ExitCode::FAILURE
        }
    }
}
