//! `purged <notes pack> <socket> [dir]`: a refused write keeps its revision on its device in the
//! notes demo's own workload (docs/spec/mutations/revisions.yaml, Archive, Origin), real kernel
//! cores over the demo's pack and its deployment's functions in process, as `spaced.rs` plays them.
//!
//! Alice trashes her shared space's page (`pages:trash`) and, offline, deletes it for good
//! (`pages:purge`), which deletes the page row; Bob, an editor, takes it out of the trash
//! (`pages:restore`) meanwhile, so the purge's replay throws `NOT_TRASHED`. Once Alice is back the
//! page stands again, and her page view of it, holding `rev:newest` and `rev:list` as the demo's
//! does, shows the purge's `rejected` revision through both, with its code: the view held
//! throughout (`open`), closed while the space's trash list purges and opened once she is back
//! (`trash`), and, as the React Native app's Home reads it, only Home's refused card and the
//! page's history opened once she is back (`home`), on a device that never opened the page
//! (`unopened`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::spaced::id;
use super::{Driven, Peer, Socket, URL, World, object, request, token};

const BLOCKS: u32 = 24;
const OUTLINE: u32 = 25;
const ME: u32 = 26;
const SPACE: u32 = 27;
const TRASHED: u32 = 28;
const MEMBERS: u32 = 29;
const PAGE: u32 = 30;
const NEWEST: u32 = 31;
const LISTED: u32 = 32;

/// Alice's shared space and its page, holding one block of hers where she `viewed` it, with Bob an
/// editor by link.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the space, its invite, its member and the page's block"
)]
fn space(pack: &str, program: &str, dir: &Path, viewed: bool) -> Result<(World, Value), String> {
    let mut world = World {
        socket: Socket::serving(program, "notes")?,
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
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String("Doomed".to_owned())),
        ]),
    )?;
    let page = id(&mut world.socket, "pages", 0)?;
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
    watch(
        &mut world,
        0,
        &[(MEMBERS, "members:list", object(&[("space", space.clone())]))],
    )?;
    world.call(
        0,
        CallKind::Mutation,
        "members:create",
        &object(&[
            ("space", space.clone()),
            ("user", Value::String("bob".to_owned())),
            ("name", Value::String("bob".to_owned())),
            ("role", Value::String("editor".to_owned())),
        ]),
    )?;
    let mut held = vec![
        (SPACE, "spaces:get", object(&[("id", space.clone())])),
        (
            TRASHED,
            "pages:trashed",
            object(&[("space", space.clone())]),
        ),
        (ME, "people:me", object(&[])),
    ];
    if !viewed {
        watch(&mut world, 0, &held)?;
        return Ok((world, page));
    }
    held.extend(view(&page));
    watch(&mut world, 0, &held)?;
    world.call(
        0,
        CallKind::Mutation,
        "blocks:insert",
        &object(&[
            ("space", space),
            ("page", page.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("key", Value::String("block-0".to_owned())),
            ("type", Value::String("paragraph".to_owned())),
            ("props", object(&[])),
            ("text", Value::String("kept".to_owned())),
        ]),
    )?;
    Ok((world, page))
}

fn watch(world: &mut World, at: usize, watches: &[(u32, &str, Value)]) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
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
    )?;
    world.settle()
}

/// What device `at`'s watch `watch` last showed, as its newest publication naming it answered.
fn shown(world: &World, at: usize, watch: u32) -> Result<Value, String> {
    let peer = world.peers.get(at).ok_or("no such device")?;
    let publication = peer
        .driven
        .published
        .as_ref()
        .and_then(|published| {
            published
                .iter()
                .rev()
                .find(|publication| publication.subscribers.contains(&watch))
        })
        .ok_or("nothing shown")?;
    match &publication.answer {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(value).map_err(|_| "bytes that are no value".to_owned())
        }
        Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => Err(format!(
            "refused: {} {}",
            failure.code.as_deref().unwrap_or("uncoded"),
            failure.message
        )),
        other => Err(format!("{other:?}")),
    }
}

fn rejected(revision: &Value) -> Option<String> {
    (revision.get("origin").and_then(Value::as_str) == Some("rejected")).then(|| {
        let code = revision
            .get("data")
            .and_then(|data| data.get("code"))
            .and_then(Value::as_str)
            .or_else(|| revision.get("code").and_then(Value::as_str));
        code.unwrap_or("no code").to_owned()
    })
}

/// Where Alice reads the page's revisions once she is back.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// Her page view, held throughout.
    Open,
    /// Her page view, closed while the trash list purges and opened again.
    Trash,
    /// Home's refused card (`rev:newest`) and the page's history (`rev:list`) alone, the page view
    /// closed since before the trash, as the React Native app's Home reads them.
    Home,
    /// Home's card and the page's history alone, on a device that never opened the page.
    Unopened,
}

impl Flow {
    const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Trash => "trash",
            Self::Home => "home",
            Self::Unopened => "unopened",
        }
    }
}

/// The demo's page view of `page`: the page, its blocks and outline, and its revisions.
fn view(page: &Value) -> Vec<(u32, &'static str, Value)> {
    let opts = |n: f64| object(&[("numItems", Value::Float64(n)), ("cursor", Value::Null)]);
    vec![
        (PAGE, "pages:get", object(&[("id", page.clone())])),
        (
            BLOCKS,
            "pages:blocks",
            object(&[("id", page.clone()), ("paginationOpts", opts(256.0))]),
        ),
        (OUTLINE, "pages:outline", object(&[("id", page.clone())])),
        (NEWEST, "rev:newest", object(&[("id", page.clone())])),
        (
            LISTED,
            "rev:list",
            object(&[("id", page.clone()), ("paginationOpts", opts(64.0))]),
        ),
    ]
}

/// docs/spec/mutations/revisions.yaml, Archive, Origin, Own: the purge refused on its replay, the
/// page view held throughout (`open`) or closed while the trash list purges and opened once Alice
/// is back (`trash`), as the demo's Trash screen does.
fn purge(pack: &str, program: &str, dir: &Path, flow: Flow) -> Result<Vec<String>, String> {
    let open = flow == Flow::Open;
    let (mut world, page) = space(
        pack,
        program,
        &dir.join(flow.name()),
        flow != Flow::Unopened,
    )?;
    let at = object(&[("id", page.clone())]);
    let viewed = view(&page);
    if open {
        watch(&mut world, 0, &viewed)?;
    } else if flow != Flow::Unopened {
        let alice = world.peers.first_mut().ok_or("no such device")?;
        alice.driven.drive(
            viewed
                .iter()
                .map(|(watch, ..)| CoreInput::Unwatch { watch: *watch })
                .collect(),
        )?;
        world.settle()?;
    }
    // The trash's `expire` waits out the retention, which the socket's scheduler would run at once.
    world.socket.hold()?;
    world.call(0, CallKind::Mutation, "pages:trash", &at)?;
    world.network(0, false)?;
    world.call(0, CallKind::Mutation, "pages:purge", &at)?;
    world.call(1, CallKind::Mutation, "pages:restore", &at)?;
    world.socket.released()?;
    world.settle()?;
    world.network(0, true)?;
    if !open {
        let alice = world.peers.first_mut().ok_or("no such device")?;
        alice.driven.published = Some(Vec::new());
        let reopened: Vec<_> = viewed
            .iter()
            .filter(|(watch, ..)| flow == Flow::Trash || [NEWEST, LISTED].contains(watch))
            .cloned()
            .collect();
        watch(&mut world, 0, &reopened)?;
    }
    let mut failures = Vec::new();
    let standing = world
        .socket
        .rows("pages")?
        .iter()
        .any(|row| row["_id"].as_str() == page.as_str());
    if !standing {
        failures.push(format!(
            "{}: the deployment holds no page once Bob restored it",
            flow.name()
        ));
    }
    let newest = shown(&world, 0, NEWEST);
    let newest_code = newest.as_ref().ok().and_then(rejected);
    if newest_code.is_none() {
        failures.push(format!(
            "{}: rev:newest shows {newest:?}, not the refused purge's rejected revision",
            flow.name()
        ));
    }
    let listed = shown(&world, 0, LISTED);
    let listed_codes: Vec<String> = match listed.as_ref().ok().and_then(|value| value.get("page")) {
        Some(Value::Array(page)) => page.iter().filter_map(rejected).collect(),
        _ => Vec::new(),
    };
    if listed_codes.is_empty() {
        failures.push(format!(
            "{}: rev:list shows {listed:?}, holding no rejected revision",
            flow.name()
        ));
    }
    // Whether the device kept the revision: a page returning the row whole holds it, so the same
    // reads then run on the device (docs/spec/mutations/revisions.yaml, Own).
    let mut kept = None;
    if flow == Flow::Unopened {
        let held: Vec<_> = view(&page)
            .into_iter()
            .filter(|(watch, ..)| [PAGE, BLOCKS].contains(watch))
            .collect();
        watch(&mut world, 0, &held)?;
        let newest = shown(&world, 0, NEWEST).ok().as_ref().and_then(rejected);
        let listed: Vec<String> = match shown(&world, 0, LISTED)
            .ok()
            .as_ref()
            .and_then(|value| value.get("page"))
        {
            Some(Value::Array(page)) => page.iter().filter_map(rejected).collect(),
            _ => Vec::new(),
        };
        kept =
            Some(serde_json::json!({ "rev:newest rejected": newest, "rev:list rejected": listed }));
    }
    println!(
        "purged {}",
        serde_json::json!({
            "flow": flow.name(),
            "page standing": standing,
            "rev:newest rejected": newest_code,
            "rev:list rejected": listed_codes,
            "once the page is held": kept,
        })
    );
    Ok(failures)
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale purged <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/purged"),
        PathBuf::from,
    );
    let mut failures = Vec::new();
    for flow in [Flow::Open, Flow::Trash, Flow::Home, Flow::Unopened] {
        match purge(pack, program, &dir, flow) {
            Ok(mut found) => failures.append(&mut found),
            Err(error) => failures.push(format!("purge: {error}")),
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
