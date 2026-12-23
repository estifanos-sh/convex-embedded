//! `founded <notes pack> <pack> <socket> [dir]`: a sealed space created while its creator's keys
//! load (docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Unkeyed;
//! `lean/Embedded/Rode.lean`, Kept).
//!
//! - The space, a proposed rule change: today a creation's sealed argument is laid as a stand-in
//!   while its keys load, since its audience is the row the call inserts (docs/spec/fields/sealed.yaml,
//!   Laid), so its rerun is refused. Alice's network drops and returns, and before her keys answer again
//!   she creates a shared space in the notes demo (`spaces:create`), its name sealed: the call
//!   parks. Her app is killed and opened again, and her keys land. The deployment holds the space
//!   once, its keyring orders its first `Key` right after its root, and Alice invites Bob by link, adds him
//!   (`members:create`), and Bob opens the space and reads its name (docs/spec/sync/keys.yaml,
//!   Borne, Added; docs/spec/storage/outbox.md, Parked).
//! - Heard: a second device of Bob's, in the bench application, holds no key of his account, its
//!   keys `locked` (docs/spec/sync/keys.yaml, Unlocked). It creates a sealed vault (`vaults:create`)
//!   while its keys load, and goes offline with its app alive: the call waits, its caller
//!   unanswered, and the device keeps no revision of it (docs/spec/runtime/kernel.yaml, Loaded).
//! - Halted, a proposed rule change: the same with the app killed and opened offline, its keys still
//!   held by no device of its own. Today its rerun meets the stand-in its sealed pay was laid as
//!   (docs/spec/fields/sealed.yaml, Laid) and refuses it `EMBEDDED_UNHELD`, keeping a `rejected`
//!   revision whose pay is null; proposed, it waits as with the app alive (principles.NoLoss).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreEffect, CoreInput, Stand};
use value::Value;

use super::parked::{booted, text};
use super::{Driven, Peer, Socket, URL, World, object, paginated, request, token};

const SPACE: &str = "proposed, changing fields/sealed.yaml, Laid: a sealed space created while its creator's keys load, its app killed and opened again, is held once by the deployment once the keys land, its root carrying its first Key, and a member added after opens it (runtime/kernel.yaml, Loaded; sync/keys.yaml, Borne, Added; storage/outbox.md, Parked; principles.NoLoss)";
const HEARD: &str = "a sealed vault created while its keys load on a device holding no key of its account, locked, which then goes offline with its app alive: the call waits, its caller unanswered, its outbox holding it once with its run, and the device keeps no revision of it, and no vault lands (runtime/kernel.yaml, Loaded; storage/outbox.md, Parked; mutations/revisions.yaml, Called)";
const HALTED: &str = "proposed, changing fields/sealed.yaml, Laid: the same call with its app killed and opened offline still waits as it waited with the app alive, for a relaunch moves no fact it waits on, its outbox holding it once with its run and its sealed pay as an envelope its rerun can open, never a stand-in, which would lose the pay the user gave (runtime/kernel.yaml, Loaded; storage/outbox.md, Parked; principles.NoLoss)";
const NAME: &str = "Founded";
const RUN: &str = "founded";
const MEMBERS: u32 = 15;
/// Bob's second device, which holds no key of his account.
const FRESH: usize = 2;

/// A case of the row: its faults, run in the directory it is handed.
type Case<'a> = &'a dyn Fn(&Path) -> Result<Vec<String>, String>;

/// Device `at`'s app opened again and its host's token read answered, so its provider stands
/// admitted while its keys load until the deployment answers, then its call of `name`, driven
/// before the world takes a turn: the call.
fn loading(world: &mut World, at: usize, name: &str, args: &Value) -> Result<u32, String> {
    world.relaunched(at, true, &mut |driven| driven.relaunch_crashed(true))?;
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let heard = peer
        .driven
        .heard
        .as_mut()
        .map_or_else(Vec::new, std::mem::take);
    let answers = heard
        .into_iter()
        .filter_map(|effect| match effect {
            CoreEffect::Auth { op, provider, .. } => Some(peer.answer(op, provider, None)),
            _ => None,
        })
        .collect();
    peer.driven.drive(answers)?;
    let call = peer.driven.next_call();
    let stand = Stand::Provider {
        provider: peer.provider,
    };
    peer.driven.drive(vec![CoreInput::Call {
        call,
        request: CallRequest {
            stand,
            ..request(CallKind::Mutation, name, args)
        },
    }])?;
    if let Some(answer) = peer.driven.settled(call) {
        return Err(format!("{name} settled at once, not parked: {answer:?}"));
    }
    Ok(call)
}

/// The deployment's rows of `table` whose `field` is `value`.
fn rows_where(
    socket: &mut Socket,
    table: &str,
    field: &str,
    value: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, String> {
    Ok(socket
        .rows(table)?
        .into_iter()
        .filter(|row| &row[field] == value)
        .collect())
}

/// Whether the space's keyring orders its first `Key` right after its root, the generation its
/// keyring stands keyed under (docs/spec/sync/keys.yaml, Borne): a fault where it does not.
fn first_key(socket: &mut Socket, space: &serde_json::Value) -> Result<Option<String>, String> {
    let rings: Vec<serde_json::Value> = socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| ring["table"] == "spaces" && &ring["row"] == space)
        .collect();
    let [ring] = rings.as_slice() else {
        return Ok(Some(format!(
            "the space has {} keyrings, not one",
            rings.len()
        )));
    };
    let mut entries = rows_where(socket, "entries", "keyring", &ring["_id"])?;
    entries.retain(|entry| entry["staged"].is_null());
    entries.sort_by(|a, b| {
        a["at"]
            .as_f64()
            .partial_cmp(&b["at"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let key = &ring["status"]["key"];
    let second = entries.get(1);
    Ok((ring["status"]["kind"] != "keyed"
        || second.is_none_or(|entry| &entry["key"] != key || !entry["member"].is_null()))
    .then(|| {
        format!(
            "the space's keyring is {} and its entry after the root is {second:?}, not its first Key",
            ring["status"]
        )
    }))
}

/// The faults of [`SPACE`], none when the space is held once and Bob reads its name.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the parked create, its reopen, the invite and the member's open"
)]
fn space(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    world.socket.write(
        "samples:workspace",
        &serde_json::json!({
            "user": "alice",
            "name": "alice",
            "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
        }),
    )?;
    let seeded: Vec<serde_json::Value> = world.socket.rows("spaces")?;
    loading(
        &mut world,
        0,
        "spaces:create",
        &object(&[("kind", text("shared")), ("name", text(NAME))]),
    )?;
    world.relaunched(0, true, &mut |driven| driven.relaunch_crashed(true))?;
    world.settle()?;
    let mut faults = Vec::new();
    let created: Vec<serde_json::Value> = world
        .socket
        .rows("spaces")?
        .into_iter()
        .filter(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
        .collect();
    if created.len() != 1 {
        faults.push(format!(
            "the deployment holds {} spaces of the parked create, not one",
            created.len()
        ));
    }
    let Some(id) = created.first().map(|row| row["_id"].clone()) else {
        world.socket.close();
        return Ok(faults);
    };
    let names = rows_where(&mut world.socket, "names", "space", &id)?.len();
    if names != 1 {
        faults.push(format!("the space holds {names} names, not one"));
    }
    faults.extend(first_key(&mut world.socket, &id)?);
    let space = Value::String(id.as_str().unwrap_or_default().to_owned());
    let joined = (|| -> Result<String, String> {
        world.call(
            0,
            CallKind::Mutation,
            "_embedded/keys:invite",
            &object(&[("audience", space.clone()), ("url", text(URL))]),
        )?;
        let link = world
            .peers
            .first()
            .and_then(|alice| alice.shares.last())
            .and_then(|link| link.split_once('#'))
            .map(|(_, text)| text.to_owned())
            .ok_or("no invite link")?;
        world.call(
            1,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", Value::String(link))]),
        )?;
        let alice = world.peers.first_mut().ok_or("no alice")?;
        let provider = alice.provider;
        alice.driven.drive(vec![CoreInput::Watch {
            watch: MEMBERS,
            provider,
            request: request(
                CallKind::Query,
                "members:list",
                &paginated(&[("space", space.clone())]),
            ),
            hosted: true,
        }])?;
        world.settle()?;
        world.call(
            0,
            CallKind::Mutation,
            "members:create",
            &object(&[
                ("space", space.clone()),
                ("user", text("bob")),
                ("name", text("bob")),
                ("role", text("editor")),
            ]),
        )?;
        let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
        let fingerprint = state
            .get("fingerprint")
            .and_then(Value::as_str)
            .ok_or("bob's keys show no fingerprint")?
            .to_owned();
        world.call(
            0,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", Value::String(fingerprint))]),
        )?;
        world.settle()?;
        let got = world.call(1, CallKind::Query, "spaces:get", &object(&[("id", space)]))?;
        Ok(got
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned())
    })();
    match joined {
        Ok(name) if name == NAME => {}
        Ok(name) => faults.push(format!("bob opens the space named {name:?}, not {NAME:?}")),
        Err(error) => faults.push(format!("bob never opens the space: {error}")),
    }
    world.socket.close();
    Ok(faults)
}

/// The faults of [`HEARD`], with the app alive, or of [`HALTED`], once `killed`: none when the
/// call still waits, no revision of it is kept, and no vault lands.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the locked device, its parked call, its end and what its store keeps"
)]
fn halted(pack: &str, program: &str, dir: &Path, killed: bool) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let mut fresh = Peer::new("bob", 3, Driven::apart(pack, &dir.join("bob-fresh"))?);
        fresh.token = token("bob");
        fresh.boot()?;
        world.peers.push(fresh);
        world.settle()?;
        let mut faults = Vec::new();
        let locked = |world: &mut World, when: &str, offline: bool| -> Option<String> {
            match world.call(FRESH, CallKind::Query, "_embedded/keys:state", &object(&[])) {
                Ok(state) => {
                    let kind = state
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    (kind != "locked").then(|| {
                        format!("bob's fresh device shows keys {kind:?} {when}, not locked")
                    })
                }
                // docs/spec/sync/keys.yaml, Unlocked: offline, a device holding no key of its
                // account may be refused its state.
                Err(error) if offline && error.contains("EMBEDDED_UNHELD") => None,
                Err(error) => Some(format!("bob's fresh device's keys {when}: {error}")),
            }
        };
        faults.extend(locked(&mut world, "before its call", false));
        let pay = object(&[("owner", text("bob")), ("salary", Value::Float64(1.0))]);
        let call = loading(
            &mut world,
            FRESH,
            "vaults:create",
            &object(&[("run", text(RUN)), ("pay", pay)]),
        )?;
        if killed {
            world.relaunched(FRESH, false, &mut |driven| driven.relaunch_crashed(false))?;
        } else {
            let bob = world.peers.get_mut(FRESH).ok_or("no fresh device")?;
            bob.online = false;
            bob.driven
                .drive(vec![CoreInput::Network { online: false }])?;
        }
        world.settle()?;
        if !killed {
            let heard = world
                .peers
                .get_mut(FRESH)
                .ok_or("no fresh device")?
                .driven
                .settled(call);
            if let Some(answer) = heard {
                faults.push(format!(
                    "the waiting caller of vaults:create hears {answer:?}"
                ));
            }
        }
        faults.extend(locked(&mut world, "once offline", true));
        let called = world.call(FRESH, CallKind::Query, "vaults:called", &object(&[]))?;
        let kept: Vec<&Value> =
            called
                .get("page")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |page| {
                    page.iter()
                        .filter(|revision| {
                            revision.get("path").and_then(Value::as_str) == Some("vaults:create")
                        })
                        .collect()
                });
        if let Some(revision) = kept.first() {
            let pay = revision
                .get("data")
                .and_then(|data| data.get("args"))
                .and_then(|args| args.get("pay"));
            faults.push(format!(
                "bob's fresh device keeps {} revisions of vaults:create, the first {:?}, its sealed pay {}",
                kept.len(),
                super::oracle::rejected(revision),
                if pay == Some(&Value::Null) {
                    "the stand-in null, so the pay the user gave is lost".to_owned()
                } else {
                    format!("{pay:?}")
                }
            ));
        }
        let standing = world
            .peers
            .get(FRESH)
            .ok_or("no fresh device")?
            .driven
            .core
            .standing();
        let held = std::cell::RefCell::new(Vec::new());
        world.restart_between(FRESH, false, &|path| {
            *held.borrow_mut() = waiting(path, &standing)?;
            Ok(())
        })?;
        match held.into_inner().as_slice() {
            [recoverable] if *recoverable || !killed => {}
            [_] => faults.push(
                "the waiting vaults:create holds its sealed pay as a stand-in, so the pay the user gave is lost"
                    .to_owned(),
            ),
            held => faults.push(format!(
                "bob's fresh device's outbox holds {} waiting vaults:create of its run, not one",
                held.len()
            )),
        }
        let bob = world.peers.get_mut(FRESH).ok_or("no fresh device")?;
        bob.online = true;
        bob.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        world.settle()?;
        let landed = rows_where(&mut world.socket, "vaults", "run", &serde_json::json!(RUN))?.len();
        if landed != 0 {
            faults.push(format!("the deployment holds {landed} vaults of the call"));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
}

/// The waiting calls of `vaults:create` naming [`RUN`] that the closed store at `path` holds in
/// its outbox under `standing`, each whether its sealed pay is laid as an envelope, which its rerun
/// can open, rather than a stand-in (docs/spec/fields/sealed.yaml, Laid).
fn waiting(path: &Path, standing: &str) -> Result<Vec<bool>, String> {
    let store = storage::EmbeddedStore::open(
        &path.to_string_lossy(),
        "",
        standing,
        super::super::device::entropy(),
        crate::KEY,
        super::super::device::now(1),
    )
    .map_err(|error| error.to_string())?;
    let requeued = store
        .outbox()
        .carry(&[], &[])
        .map_err(|error| error.to_string())?;
    let held = requeued
        .replays
        .iter()
        .chain(requeued.waiting.iter().map(|(carried, ..)| carried))
        .chain(&requeued.loading)
        .filter(|carried| {
            carried.path == "vaults:create"
                && carried.args.get("run").and_then(Value::as_str) == Some(RUN)
        })
        .map(|carried| {
            matches!(
                carried
                    .args
                    .get("pay")
                    .and_then(|pay| pay.get(storage::LAID)),
                Some(Value::Bytes(_))
            )
        })
        .collect();
    store.close().map_err(|error| error.to_string())?;
    Ok(held)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(notes), Some(pack), Some(program)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("usage: bench-core scale founded <notes pack> <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(3).map_or_else(
        || std::env::temp_dir().join("device-harness").join("founded"),
        PathBuf::from,
    );
    let cases: [(&str, Case<'_>); 3] = [
        (SPACE, &|at| space(notes, program, at)),
        (HEARD, &|at| halted(pack, program, at, false)),
        (HALTED, &|at| halted(pack, program, at, true)),
    ];
    let mut pass = true;
    for (gate, case) in cases {
        let at = dir.join(match gate {
            SPACE => "space",
            HEARD => "heard",
            _ => "halted",
        });
        let faults = match std::fs::create_dir_all(&dir).and_then(|()| std::fs::create_dir(&at)) {
            Ok(()) => {
                let ran = case(&at);
                std::fs::remove_dir_all(&at).ok();
                ran.unwrap_or_else(|error| vec![format!("could not run: {error}")])
            }
            Err(error) => vec![format!("could not run: {}: {error}", at.display())],
        };
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": faults.is_empty() })
        );
        for fault in &faults {
            eprintln!("RED founded: {fault}");
        }
        pass &= faults.is_empty();
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
