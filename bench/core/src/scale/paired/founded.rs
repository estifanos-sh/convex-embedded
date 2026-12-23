//! `founded <notes pack> <pack> <socket> [dir]`: a sealed space created while its creator's keys
//! load (docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Unkeyed;
//! `lean/Embedded/Rode.lean`, Kept).
//!
//! - The space: Alice's network drops and returns, and before her keys answer again
//!   she creates a shared space in the notes demo (`spaces:create`), its name sealed: the call
//!   parks. Her app is killed and opened again, and her keys land. The deployment holds the space
//!   once, and its root carries its first `Key`: Alice invites Bob by link, adds him
//!   (`members:create`), and Bob opens the space and reads its name (docs/spec/sync/keys.yaml,
//!   Borne, Added; docs/spec/storage/outbox.md, Parked).
//! - Halted: Bob, in the bench application, creates a sealed vault
//!   (`vaults:create`) while his keys load, his app is killed and opened offline, so no keys can
//!   come: the call is refused `EMBEDDED_UNHELD` with no caller left, and his device keeps it as a
//!   `rejected` revision of `vaults:create` holding its arguments; once he is back online the
//!   deployment holds no such vault (docs/spec/mutations/online.yaml, Offline;
//!   docs/spec/mutations/revisions.yaml, Called; Principle 5).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreEffect, CoreInput, Stand};
use value::Value;

use super::parked::{booted, text};
use super::{Driven, Peer, Socket, URL, World, object, paginated, request, token};

const SPACE: &str = "a sealed space created while its creator's keys load, its app killed and opened again, is held once by the deployment once the keys land, its root carrying its first Key, and a member added after opens it (runtime/kernel.yaml, Loaded; sync/keys.yaml, Borne, Added; storage/outbox.md, Parked; principles.NoLoss)";
const HALTED: &str = "a sealed vault created while its creator's keys load, its app killed and opened offline so no keys can come, is refused EMBEDDED_UNHELD and kept as one rejected revision of its call holding its arguments, and no vault lands (mutations/online.yaml, Offline; mutations/revisions.yaml, Called; principles.NoLoss)";
const NAME: &str = "Founded";
const RUN: &str = "founded";
const MEMBERS: u32 = 15;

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

/// The faults of [`HALTED`], none when the call is kept as one `rejected` revision holding its
/// arguments and no vault lands.
fn halted(pack: &str, program: &str, dir: &Path) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| -> Result<Vec<String>, String> {
        let pay = object(&[("owner", text("bob")), ("salary", Value::Float64(1.0))]);
        loading(
            &mut world,
            1,
            "vaults:create",
            &object(&[("run", text(RUN)), ("pay", pay)]),
        )?;
        world.relaunched(1, false, &mut |driven| driven.relaunch_crashed(false))?;
        world.settle()?;
        let mut faults = Vec::new();
        let called = world.call(1, CallKind::Query, "vaults:called", &object(&[]))?;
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
        let codes: Vec<String> = kept
            .iter()
            .filter_map(|revision| super::oracle::rejected(revision))
            .collect();
        if codes != ["EMBEDDED_UNHELD"] {
            faults.push(format!(
                "bob's device keeps the rejected revisions {codes:?} of vaults:create, not one EMBEDDED_UNHELD"
            ));
        }
        let argued = kept.iter().any(|revision| {
            revision
                .get("data")
                .and_then(|data| data.get("args"))
                .and_then(|args| args.get("run"))
                .and_then(Value::as_str)
                == Some(RUN)
        });
        if !argued {
            faults.push("the rejected revision holds no call arguments naming its run".to_owned());
        }
        let bob = world.peers.get_mut(1).ok_or("no bob")?;
        bob.online = true;
        bob.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        world.settle()?;
        let landed = rows_where(&mut world.socket, "vaults", "run", &serde_json::json!(RUN))?.len();
        if landed != 0 {
            faults.push(format!(
                "the deployment holds {landed} vaults of the refused call"
            ));
        }
        Ok(faults)
    })();
    world.socket.close();
    ran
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
    let cases: [(&str, Case<'_>); 2] = [
        (SPACE, &|at| space(notes, program, at)),
        (HALTED, &|at| halted(pack, program, at)),
    ];
    let mut pass = true;
    for (gate, case) in cases {
        let at = dir.join(if gate == SPACE { "space" } else { "halted" });
        std::fs::remove_dir_all(&at).ok();
        let faults = std::fs::create_dir_all(&at)
            .map_err(|error| format!("{}: {error}", at.display()))
            .and_then(|()| case(&at))
            .unwrap_or_else(|error| vec![format!("could not run: {error}")]);
        std::fs::remove_dir_all(&at).ok();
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
