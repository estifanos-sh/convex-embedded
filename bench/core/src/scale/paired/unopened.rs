//! `unopened <notes pack> <socket.mjs> [dir]`: the sealed titles a device's page list shows offline,
//! real kernel cores over the notes demo's pack and its deployment's functions in process, as
//! `spaced.rs` plays them.
//!
//! Gated: Alice creates a private space and pages in it on one device; her second device, signed in
//! after them and linked by the first, relaunches online and holds the space's top level, then
//! relaunches offline with its deployment configured, as the notes app opens offline, and holds it
//! again, then relaunches with its network reported up and every dial refused, as a host that
//! reports nothing meets a network that carries nothing, and holds it again, then opens with no
//! deployment, its watches made unhosted as a client given no URL makes them, and holds it again.
//! Each list shows every title as online, opened: the store holds the space's key, and a value
//! whose key is still loading loads, never delivered as its envelope (docs/spec/fields/sealed.yaml,
//! Delivered, Unkeyed). The store opened with no deployment never asks its device slot, whose name
//! the deployment's origin keys (docs/spec/runtime/kernel.yaml, Slotted), so its keys stay
//! unloaded and its list loads, publishing no answer (docs/spec/fields/sealed.yaml, Unkeyed). The
//! store whose dials are refused has attached to no session since it opened, so its first refused
//! dial says the deployment is out of reach and its list answers from the store then, never after
//! a second dial the reconnect clock waits for (docs/spec/runtime/dispatch.yaml, Reach).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use bench_trace::gate;
use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, ROUNDS, Socket, World, object, page_rows, paginated, request, token};

const SPACES: u32 = 41;
const PAGES: u32 = 42;
const ALICE: u32 = 1;
const READER: u32 = 3;
const CREATED: usize = 3;
/// The milliseconds of the deployment's clock the reader's first token lasts.
const LASTS: u64 = 1000;

/// [`token`] of `user` lasting [`LASTS`] of the deployment's clock from its start, and naming no
/// lifetime, so the core never refetches it (docs/spec/sync/auth/switch.yaml, Refetch).
fn lasting(user: &str) -> String {
    super::jwt(&format!(
        r#"{{"iss":"{}","sub":"session-{user}","exp":{}}}"#,
        super::ISSUER,
        LASTS / 1000
    ))
}

/// What the reader's list published since `from`: the envelopes any answer held at a title, and
/// the last answer's titles, each its text or `None` where the row holds no string.
fn titles(world: &World, from: usize) -> Result<(usize, String, Vec<Option<String>>), String> {
    let answers: Vec<&CoreAnswer> = world
        .peer(1)?
        .driven
        .published
        .iter()
        .flatten()
        .skip(from)
        .filter(|publication| publication.subscribers.contains(&PAGES))
        .filter_map(|publication| publication.answer.as_ref())
        .collect();
    let rows = |answer: &CoreAnswer| match answer {
        CoreAnswer::Returned { value } => Value::decode(value)
            .ok()
            .and_then(page_rows)
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let envelopes = answers
        .iter()
        .flat_map(|answer| rows(answer))
        .filter(|row| matches!(row.get("title"), Some(Value::Bytes(_))))
        .count();
    let last = answers.last().map_or("none", |answer| match answer {
        CoreAnswer::Returned { .. } => "returned",
        CoreAnswer::Failed { .. } => "failed",
        _ => "other",
    });
    let shown = answers.last().map_or_else(Vec::new, |answer| {
        rows(answer)
            .iter()
            .map(|row| row.get("title").and_then(Value::as_str).map(str::to_owned))
            .collect()
    });
    Ok((envelopes, last.to_owned(), shown))
}

/// A phase's envelopes over every answer, its last answer's kind and its titles.
type Shown = (usize, String, Vec<Option<String>>);

/// A phase's [`Shown`] and the dials refused before its list's first answer.
type Refusals = (Shown, Option<u32>);

/// Every phase the reader held its list in: online, offline and with no deployment, with its dials
/// refused, and its redial's token renewed.
type Phases = ([Shown; 3], Refusals, (u32, bool));

/// Each title as its text, or `sealed` where the row holds no string.
fn listed(titles: &[Option<String>]) -> String {
    titles
        .iter()
        .map(|title| title.as_deref().unwrap_or("sealed"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The reader relaunched `online`, `deployed` or not and its every dial `refused` or not, holding
/// the space's list and the space's top level: what the list showed and the dials refused before
/// its first answer.
fn held(
    world: &mut World,
    listing: &Value,
    online: bool,
    deployed: bool,
    refused: bool,
) -> Result<Refusals, String> {
    let peer = world.peers.get_mut(1).ok_or("no reader")?;
    peer.refused = refused;
    let from = peer.refusals;
    world.relaunched(1, online, &mut |mut driven| {
        driven.relaunch_between(deployed, &|_| Ok(()))?;
        Ok(driven)
    })?;
    let peer = world.peers.get_mut(1).ok_or("no reader")?;
    let provider = peer.provider;
    peer.driven.drive(vec![
        CoreInput::Watch {
            watch: SPACES,
            provider,
            request: request(CallKind::Query, "spaces:list", &paginated(&[])),
            hosted: deployed,
        },
        CoreInput::Watch {
            watch: PAGES,
            provider,
            request: request(CallKind::Query, "pages:children", listing),
            hosted: deployed,
        },
    ])?;
    let mut first = None;
    let mut answered = |world: &mut World| -> Result<(), String> {
        if first.is_none() && titles(world, 0)?.1 != "none" {
            first = Some(world.peer(1)?.refusals - from);
        }
        Ok(())
    };
    answered(world)?;
    world.settle_each(ROUNDS, &mut answered)?;
    Ok((titles(world, 0)?, first))
}

/// The attached reader's socket lost while its token runs past its lifetime, then the deployment
/// taking its dials again: the redial opens and its first frame refuses the token, which a forced
/// read renews (docs/spec/sync/auth/switch.yaml, Refreshed; docs/spec/sync/driver.yaml, Dial). The
/// turns its watches read the store once the redial first reached the deployment, and whether the
/// token was renewed.
fn renewed(world: &mut World) -> Result<(u32, bool), String> {
    let peer = world.peers.get_mut(1).ok_or("no reader")?;
    let user = peer.user;
    let from = peer.answered.len();
    world.refuse(1, true)?;
    world.socket.elapse_by(2 * LASTS)?;
    let peer = world.peers.get_mut(1).ok_or("no reader")?;
    peer.token = super::expired(user);
    peer.refused = false;
    peer.online = true;
    peer.driven.reaches = Some(Vec::new());
    world.settle()?;
    let peer = world.peers.get_mut(1).ok_or("no reader")?;
    let reaches = peer.driven.reaches.take().unwrap_or_default();
    let fell = reaches
        .iter()
        .skip_while(|reaches| !**reaches)
        .filter(|reaches| !**reaches)
        .count();
    let refreshed = peer
        .answered
        .get(from..)
        .unwrap_or_default()
        .iter()
        .any(|(_, token)| *token == super::token(user));
    Ok((u32::try_from(fell).unwrap_or(u32::MAX), refreshed))
}

/// The titles Alice's second device shows relaunched online, relaunched offline with its deployment
/// configured, and opened with none.
fn shown(pack: &str, program: &str, dir: &Path) -> Result<Phases, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let dir = dir.join("unopened");
    let mut alice = Peer::new("alice", ALICE, Driven::apart(pack, &dir)?);
    alice.token = token("alice");
    alice.boot()?;
    world.peers.push(alice);
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String("Mine".to_owned())),
        ]),
    )?;
    let space = id(&mut world.socket, "spaces", 0)?;
    for at in 0..CREATED {
        world.call(
            0,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(format!("Note {at}"))),
            ]),
        )?;
    }
    world.settle()?;
    let mut reader = Peer::new("alice", READER, Driven::apart(pack, &dir.join("reader"))?);
    reader.token = lasting("alice");
    reader.boot()?;
    world.peers.push(reader);
    world.settle()?;
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let asked = state
        .get("request")
        .cloned()
        .ok_or("the second device shows no request to link")?;
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", asked)]),
    )?;
    world.settle()?;
    let listing = paginated(&[("space", space), ("parent", Value::Null)]);
    let (online, _) = held(&mut world, &listing, true, true, false)?;
    let renewal = renewed(&mut world)?;
    let (offline, _) = held(&mut world, &listing, false, true, false)?;
    let (refusing, first) = held(&mut world, &listing, true, true, true)?;
    world.peers.get_mut(1).ok_or("no reader")?.refused = false;
    let (undeployed, _) = held(&mut world, &listing, false, false, false)?;
    let keys = world
        .call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))
        .map_or_else(
            |failure| failure,
            |state| {
                state
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            },
        );
    eprintln!("unopened: keys opened with no deployment: {keys}");
    world.socket.close();
    std::fs::remove_dir_all(&dir).ok();
    Ok(([online, offline, undeployed], (refusing, first), renewal))
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale unopened <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/unopened"),
        PathBuf::from,
    );
    let ([online, offline, undeployed], (refusing, first), (fell, refreshed)) =
        match shown(pack, program, &dir) {
            Ok(shown) => shown,
            Err(error) => {
                eprintln!("unopened: {error}");
                return ExitCode::FAILURE;
            }
        };
    let phase = |(envelopes, last, titles): &Shown| {
        format!("{envelopes} envelopes, last {last} [{}]", listed(titles))
    };
    eprintln!(
        "unopened: online {}; offline {}; opened with no deployment {}",
        phase(&online),
        phase(&offline),
        phase(&undeployed)
    );
    let opened = |(_, _, titles): &Shown| titles.iter().filter(|title| title.is_some()).count();
    let envelopes = online.0 + offline.0 + undeployed.0;
    let held = envelopes == 0
        && opened(&online) == CREATED
        && opened(&offline) == CREATED
        && undeployed.1 == "none";
    println!(
        "{}",
        gate(
            "P4",
            "unopened: no answer of a page list hands its app a sealed title as its envelope",
            "envelopes over every answer, online and offline with its deployment, then with none",
            (CREATED as u64, CREATED as u64),
            ((online.0 + offline.0) as u64, undeployed.0 as u64),
            "= 0, every title opened online and offline, and no answer with none",
            held,
        )
    );
    let reached = first == Some(1) && opened(&refusing) == CREATED;
    eprintln!(
        "unopened: online with every dial refused {}, first answer after {} refused dials",
        phase(&refusing),
        first.map_or_else(|| "no".to_owned(), |first| first.to_string())
    );
    println!(
        "{}",
        gate(
            "P3",
            "unopened: a store reopened online whose every dial is refused answers its page list from the store at its first refused dial",
            "refused dials before the page list's first answer",
            (1, 1),
            (
                u64::from(first.unwrap_or(u32::MAX)),
                u64::from(first.unwrap_or(u32::MAX))
            ),
            "= 1, every title opened",
            reached,
        )
    );
    let renewing = fell == 0 && refreshed;
    eprintln!(
        "unopened: a redial whose token is refused fell to the store {fell} turns, token renewed {refreshed}"
    );
    println!(
        "{}",
        gate(
            "P4",
            "unopened: an attached store whose redial's token is refused renews it with its watches on the deployment's copy",
            "turns its watches read the store once the redial reached the deployment",
            (1, 1),
            (u64::from(fell), u64::from(fell)),
            "= 0, the token refused and renewed",
            renewing,
        )
    );
    if held && reached && renewing {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
