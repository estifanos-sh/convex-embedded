//! `created <notes pack> <socket> [dir]`: New page in the notes demo resolves on its device and
//! opens from it, real kernel cores over the demo's pack and its deployment's functions in
//! process, as `spaced.rs` plays them.
//!
//! Alice creates a space of each kind and holds what the iOS app holds while a space is shown
//! (`demos/notes/swift/Notes/Workspace.swift`): `people:me`, `spaces:list`, the space's
//! `spaces:get` and `pages:list`, Home's `local/recent:list` and `local/pins:pinned`. She presses
//! New page from the device that created the space, and from a second device of hers that holds
//! the space only as the deployment sent it. Each press calls `pages:create` as `Workspace.create`
//! does and opens the page's view over the id it returned (`pages:get`, `pages:edited`,
//! `pages:blocks`, `rev:newest`, and the space's `members:list`).
//!
//! Gated, each before the deployment is handed a frame: the call settles in the very turn its
//! call starts, no sync-thread fence taken before it, with the page's id, since its device run
//! returns (docs/spec/mutations/settlement.yaml, Local), and every host resumes its caller on the
//! reply that carries that settle; and the page's own queries, opened at once as the app opens them, answer from the
//! device, since each reads the device's pending write (docs/spec/queries/watches.yaml,
//! `OwnWrites`). Gated once the deployment answered: each press's push reads no keyring or entry
//! in its transaction, since it reads them on its stale snapshot, and no `mints` row, since its
//! inserts write theirs and read none (docs/spec/fields/log.yaml, Snapshot; fields/lineage.yaml,
//! Filed). Reported, not gated: `members:list`, whose range no answer has disclosed, and the
//! view opened once the deployment answered the push, which loads until its copy lands
//! (docs/spec/queries/watches.yaml, Online, `OwnWrites`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, Socket, World, object, paginated, request, token};

const ME: u32 = 40;
const SPACES: u32 = 41;
const SPACE: u32 = 42;
const LIST: u32 = 43;
const RECENT: u32 = 44;
const PINS: u32 = 45;
/// The gate of each press's push's reads in its transaction (docs/spec/fields/log.yaml, Snapshot).
const PUSHED: &str =
    "pushed: a press's push reads no keyring, entry or mints row in its transaction";
/// The gate of each press's push's receipts (docs/spec/mutations/admission.yaml, Resend, Retired).
const RECEIPTED: &str = "receipted: a press's push reads and writes no receipts row, its receipt held \
                         on its writer's admission row";
/// The first of a press's view watches, each press's ten past the last's.
const VIEW: u32 = 50;

/// What one device's presses found: its failures, its pushes' reads past the stale snapshot, and
/// its pushes' receipts rows.
struct Pressed {
    failures: Vec<String>,
    past: Vec<String>,
    paged: Vec<String>,
}

/// When a press's page opens: at once, as the app opens it, or once the deployment answered the
/// push, as the telemetry shows a page opening up to 2 s after its press.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opened {
    AtOnce,
    Answered,
}

/// Where the presses are made: on the device that created the space, or on a second device of the
/// same account, approved by the first, that holds the space only as the deployment sent it.
#[derive(Clone, Copy)]
enum Device {
    First,
    Second,
}

impl Device {
    const fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Second => "second",
        }
    }
}

fn paged(n: f64) -> Value {
    object(&[("numItems", Value::Float64(n)), ("cursor", Value::Null)])
}

/// Drives `watches` on device `at` in one turn, the deployment handed nothing.
fn subscribe(world: &mut World, at: usize, watches: &[(u32, &str, Value)]) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no device")?;
    let provider = peer.provider;
    peer.driven.drive(
        watches
            .iter()
            .map(|(watch, name, args)| CoreInput::Watch {
                watch: *watch,
                provider,
                request: request(CallKind::Query, name, args),
                hosted: true,
            })
            .collect(),
    )
}

fn publications(world: &World, at: usize) -> usize {
    world
        .peers
        .get(at)
        .and_then(|peer| peer.driven.published.as_ref())
        .map_or(0, Vec::len)
}

/// The subscribers device `at` was handed a value since publication `from`.
fn answered(world: &World, at: usize, from: usize) -> BTreeSet<u32> {
    world
        .peers
        .get(at)
        .and_then(|peer| peer.driven.published.as_ref())
        .into_iter()
        .flat_map(|published| published.iter().skip(from))
        .filter(|publication| matches!(publication.answer, Some(CoreAnswer::Returned { .. })))
        .flat_map(|publication| publication.subscribers.iter().copied())
        .collect()
}

/// Alice's space of `kind` and the device `device` names, its screen's queries held and answered.
fn world(
    pack: &str,
    program: &str,
    dir: &Path,
    kind: &str,
    device: Device,
) -> Result<(World, usize, Value), String> {
    let mut world = World {
        socket: Socket::serving(program, "notes", 0)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    let mut alice = Peer::new("alice", 1, Driven::apart(pack, &dir.join("first"))?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String(kind.to_owned())),
            ("name", Value::String("Mine".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    let at = match device {
        Device::First => 0,
        Device::Second => {
            world.call(
                0,
                CallKind::Mutation,
                "pages:create",
                &object(&[
                    ("space", space.clone()),
                    ("parent", Value::Null),
                    ("after", Value::Null),
                    ("title", Value::String("Earlier".to_owned())),
                ]),
            )?;
            let mut second = Peer::new("alice", 3, Driven::apart(pack, &dir.join("second"))?);
            second.boot()?;
            world.peers.push(second);
            world.settle()?;
            let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
            if let Some(text) = state.get("request").and_then(Value::as_str) {
                world.call(
                    0,
                    CallKind::Mutation,
                    "_embedded/keys:unlock",
                    &object(&[("value", Value::String(text.to_owned()))]),
                )?;
            }
            1
        }
    };
    subscribe(
        &mut world,
        at,
        &[
            (ME, "people:me", object(&[])),
            (SPACES, "spaces:list", paginated(&[])),
            (SPACE, "spaces:get", object(&[("id", space.clone())])),
            (LIST, "pages:list", paginated(&[("space", space.clone())])),
            (
                RECENT,
                "local/recent:list",
                object(&[("paginationOpts", paged(8.0))]),
            ),
            (
                PINS,
                "local/pins:pinned",
                object(&[("paginationOpts", paged(64.0))]),
            ),
        ],
    )?;
    world.settle()?;
    Ok((world, at, space))
}

/// Each press on `device` in a space of `kind`, judged before the deployment answers it, and the
/// reads each press's push made in its transaction past its stale snapshot.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: each press's call and its view judged"
)]
fn pressed(
    pack: &str,
    program: &str,
    dir: &Path,
    kind: &str,
    device: Device,
) -> Result<Pressed, String> {
    let label = format!("{kind} {}", device.name());
    let (mut world, at, space) = world(
        pack,
        program,
        &dir.join(format!("{kind}-{}", device.name())),
        kind,
        device,
    )?;
    let mut failures = Vec::new();
    let before = world.socket.pushes()?.len();
    for (index, opened) in [Opened::AtOnce, Opened::Answered].into_iter().enumerate() {
        let press = index + 1;
        world.settle()?;
        let peer = world.peers.get_mut(at).ok_or("no device")?;
        let call = peer.driven.next_call();
        peer.driven.settles = Some(Vec::new());
        let (step, synced) = peer.driven.ran();
        let started = std::time::Instant::now();
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "pages:create",
                &object(&[
                    ("space", space.clone()),
                    ("parent", Value::Null),
                    ("after", Value::Null),
                    ("title", Value::String(String::new())),
                ]),
            ),
        }])?;
        let wall = started.elapsed();
        let local = peer.driven.settled(call);
        let when = peer
            .driven
            .settles
            .take()
            .and_then(|settles| settles.into_iter().find(|settled| settled.call == call))
            .map(|settled| (settled.step - step, settled.synced - synced));
        // Every host resumes its caller on the reply that carries the settle (Swift's `Host.perform`,
        // Kotlin's `Device.perform`, the TypeScript performer's `settle`), so the turn that
        // carries it is when the caller resumes.
        if let Some((turns, fences)) = when.filter(|&own| own != (1, 0)) {
            failures.push(format!(
                "{label} press {press}: pages:create settled {turns} turn(s) and {fences} fence(s) \
                 after its call"
            ));
        }
        println!(
            "created {label} press {press}: settled in the call's own turn, {} µs in process",
            wall.as_micros()
        );
        let settled = if local.is_some() {
            "on the device"
        } else {
            "by the deployment"
        };
        let answer = if let Some(answer) = local {
            answer
        } else {
            failures.push(format!(
                "{label} press {press}: pages:create waited on the deployment"
            ));
            world.settle()?;
            let peer = world.peers.get_mut(at).ok_or("no device")?;
            peer.driven
                .settled(call)
                .ok_or("pages:create never settled")?
        };
        let CoreAnswer::Returned { value } = answer else {
            failures.push(format!(
                "{label} press {press}: pages:create answered no value"
            ));
            continue;
        };
        let page = Value::decode(&value).map_err(|_| "pages:create returned no value")?;
        if opened == Opened::Answered {
            world.settle()?;
        }
        let base = VIEW + 10 * u32::try_from(index).map_err(|error| error.to_string())?;
        let own = [
            (base, "pages:get", object(&[("id", page.clone())])),
            (base + 1, "pages:edited", object(&[("id", page.clone())])),
            (
                base + 2,
                "pages:blocks",
                object(&[
                    ("id", page.clone()),
                    ("parent", Value::Null),
                    ("paginationOpts", paged(64.0)),
                ]),
            ),
            (base + 3, "rev:newest", object(&[("id", page)])),
        ];
        let members = (
            base + 4,
            "members:list",
            paginated(&[("space", space.clone())]),
        );
        let view: Vec<_> = own.iter().cloned().chain([members]).collect();
        let from = publications(&world, at);
        subscribe(&mut world, at, &view)?;
        let shown = answered(&world, at, from);
        let loads: Vec<&str> = view
            .iter()
            .filter(|(watch, ..)| !shown.contains(watch))
            .map(|(_, name, _)| *name)
            .collect();
        let answering = own
            .iter()
            .filter(|(watch, ..)| shown.contains(watch))
            .count();
        let when = match opened {
            Opened::AtOnce => "at once",
            Opened::Answered => "after its push's answer",
        };
        println!(
            "created {label} press {press}: settled {settled}; its view, opened {when}, \
             answered {answering} of {} own queries on the device, loading [{}]",
            own.len(),
            loads.join(", ")
        );
        if opened == Opened::AtOnce && answering < own.len() {
            failures.push(format!(
                "{label} press {press}: the page's own view, opened at once, loads [{}]",
                loads.join(", ")
            ));
        }
    }
    world.settle()?;
    let mut past = Vec::new();
    let mut paged = Vec::new();
    let counted = |tabled: &serde_json::Value, table: &str| tabled[table].as_u64().unwrap_or(0);
    for (press, push) in world
        .socket
        .pushes()?
        .iter()
        .skip(before)
        .filter(|push| counted(&push["tabled"]["written"], "pages") > 0)
        .enumerate()
    {
        let read = &push["tabled"]["read"];
        let (keyrings, entries, mints) = (
            counted(read, "keyrings"),
            counted(read, "entries"),
            counted(read, "mints"),
        );
        let shares = counted(&push["tabled"]["written"], "mints");
        let (receipts, filed) = (
            counted(read, "receipts"),
            counted(&push["tabled"]["written"], "receipts"),
        );
        println!(
            "created {label} push {}: read receipts {receipts}, wrote receipts {filed}",
            press + 1
        );
        if receipts + filed > 0 {
            paged.push(format!(
                "{label} push {}: read {receipts} and wrote {filed} receipts rows where its \
                 acknowledged receipt and its own live on its writer's admission row \
                 (docs/spec/mutations/admission.yaml, Resend, Retired)",
                press + 1
            ));
        }
        println!(
            "created {label} push {}: read keyrings {keyrings}, entries {entries}, mints {mints} \
             in its transaction, writing {shares} mints row(s)",
            press + 1
        );
        if keyrings + entries + mints > 0 {
            past.push(format!(
                "{label} push {}: read keyrings {keyrings}, entries {entries} and mints {mints} in \
                 its transaction where its stale snapshot holds the first two and its {shares} \
                 mints row(s) are inserts that read nothing (docs/spec/fields/log.yaml, Snapshot; \
                 fields/lineage.yaml, Filed)",
                press + 1
            ));
        }
    }
    Ok(Pressed {
        failures,
        past,
        paged,
    })
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale created <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/created"),
        PathBuf::from,
    );
    let mut failures = Vec::new();
    let mut read = Vec::new();
    let mut receipted = Vec::new();
    for device in [Device::First, Device::Second] {
        for kind in ["shared", "private"] {
            match pressed(pack, program, &dir, kind, device) {
                Ok(Pressed {
                    failures: mut found,
                    mut past,
                    mut paged,
                }) => {
                    failures.append(&mut found);
                    read.append(&mut past);
                    receipted.append(&mut paged);
                }
                Err(error) => failures.push(format!("{kind} {}: {error}", device.name())),
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "gate {}",
        serde_json::json!({ "gate": PUSHED, "pass": read.is_empty() })
    );
    println!(
        "gate {}",
        serde_json::json!({ "gate": RECEIPTED, "pass": receipted.is_empty() })
    );
    failures.append(&mut read);
    failures.append(&mut receipted);
    for failure in &failures {
        eprintln!("RED {failure}");
    }
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
