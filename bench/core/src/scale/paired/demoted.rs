//! `demoted <notes pack> <socket> [dir]`: a role change the deployment refuses keeps its revision on
//! its device and shows on the notes demo's Members sheet (docs/spec/mutations/revisions.yaml,
//! Archive, Own), real kernel cores over the demo's pack and its deployment's functions in
//! process, as `purged.rs` plays them.
//!
//! Alice owns a shared space and makes Bob an owner beside her, with Carol and Dan its other
//! members. Bob's Members sheet holds `members:list` and `members:refused` throughout. Bob goes
//! offline, Alice demotes him to editor, and Bob, unaware, makes Carol a viewer (`members:update`),
//! which the deployment refuses `FORBIDDEN` once he is back. In `alone` no other member write
//! follows his; in `after` Alice's applied write to Dan's role lands after Bob's offline one. Each
//! must show the refusal on Bob's sheet.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::purged::{rejected, shown, watch};
use super::spaced::id;
use super::{Driven, Peer, Socket, URL, World, object, paginated, token};

const MEMBERS: u32 = 40;
const REFUSED: u32 = 41;

/// What follows Bob's offline write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// No other member write.
    Alone,
    /// Alice's applied role change of Dan, after Bob's write.
    After,
}

impl Flow {
    const fn name(self) -> &'static str {
        match self {
            Self::Alone => "alone",
            Self::After => "after",
        }
    }
}

fn member(world: &mut World, user: &str) -> Result<Value, String> {
    world
        .socket
        .rows("members")?
        .iter()
        .find(|row| row["user"].as_str() == Some(user))
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or_else(|| format!("the deployment holds no member {user}"))
}

fn role(world: &mut World, at: usize, member: &Value, role: &str) -> Result<Value, String> {
    world.call(
        at,
        CallKind::Mutation,
        "members:update",
        &object(&[
            ("id", member.clone()),
            ("role", Value::String(role.to_owned())),
        ]),
    )
}

/// Alice's shared space, Bob in it by link and an owner beside her, Carol and Dan its editors.
fn space(pack: &str, program: &str, dir: &Path) -> Result<(World, Value), String> {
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
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Room".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", space.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    let text = world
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
        &object(&[("value", Value::String(text))]),
    )?;
    for (user, role) in [("bob", "owner"), ("carol", "editor"), ("dan", "editor")] {
        world.call(
            0,
            CallKind::Mutation,
            "members:create",
            &object(&[
                ("space", space.clone()),
                ("user", Value::String(user.to_owned())),
                ("name", Value::String(user.to_owned())),
                ("role", Value::String(role.to_owned())),
            ]),
        )?;
    }
    Ok((world, space))
}

fn demote(pack: &str, program: &str, dir: &Path, flow: Flow) -> Result<Vec<String>, String> {
    let (mut world, space) = space(pack, program, dir)?;
    let at = [("space", space)];
    watch(
        &mut world,
        1,
        &[
            (MEMBERS, "members:list", paginated(&at)),
            (REFUSED, "members:refused", object(&at)),
        ],
    )?;
    let (bob, carol, dan) = (
        member(&mut world, "bob")?,
        member(&mut world, "carol")?,
        member(&mut world, "dan")?,
    );
    world.network(1, false)?;
    role(&mut world, 0, &bob, "editor")?;
    role(&mut world, 1, &carol, "viewer")?;
    if flow == Flow::After {
        role(&mut world, 0, &dan, "viewer")?;
    }
    world.network(1, true)?;
    world.settle()?;
    let mut failures = Vec::new();
    let refused = shown(&world, 1, REFUSED);
    let code = refused
        .as_ref()
        .ok()
        .and_then(|kept| kept.get("revision"))
        .and_then(rejected);
    if code.is_none() {
        failures.push(format!(
            "{}: members:refused shows {refused:?}, not Bob's refused role change",
            flow.name()
        ));
    }
    let carol_role = world
        .socket
        .rows("members")?
        .iter()
        .find(|row| row["user"].as_str() == Some("carol"))
        .and_then(|row| row["role"].as_str().map(str::to_owned));
    println!(
        "demoted {}",
        serde_json::json!({
            "flow": flow.name(),
            "carol on the deployment": carol_role,
            "members:refused rejected": code,
        })
    );
    Ok(failures)
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale demoted <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/demoted"),
        PathBuf::from,
    );
    let mut failures = Vec::new();
    for flow in [Flow::Alone, Flow::After] {
        match demote(pack, program, &dir.join(flow.name()), flow) {
            Ok(mut found) => failures.append(&mut found),
            Err(error) => failures.push(format!("demoted: {error}")),
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    for failure in &failures {
        eprintln!("RED {failure}");
    }
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
