//! `owned <notes pack> <socket> [dir]`: which of the notes demo's queries show a write its own
//! device makes, real kernel cores over the demo's pack and its deployment's functions in process,
//! as `created.rs` plays them.
//!
//! Alice's one client watches a page's queries (`pages:get`, `pages:edited`, `pages:blocks`) beside
//! its space's (`pages:list`, `pages:edits`, `pages:children`, `pages:trashed`) and `spaces:list`,
//! which returns the membership each page query checks, as the web app's sidebar, space list and page
//! view do, and makes one write: online, offline, or offline and then relaunched over the store
//! before it is read. Each query's answer is taken before the write, once the write's
//! turn ended with the deployment handed nothing, and once the deployment answered it.
//!
//! Gated: every query that returns each row it reads shows the write in that turn, whatever its
//! client watches beside it, and the client's call settles in it (docs/spec/queries/watches.yaml,
//! `OwnWrites`, Unreturned, Landed; docs/spec/mutations/settlement.yaml, Local). Gated beside it:
//! `pages:edits`, which reads each page's newest block and returns none, keeps the deployment's
//! answer until its next, so a page made offline has no last edit there rather than a wrong one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput, Stand};
use value::{Object, Value};

use super::spaced::id;
use super::{Driven, Peer, Socket, World, object, paginated, request, token};

/// The first of the client's watches, numbered as [`Stage::watches`] lists them.
const BASE: u32 = 40;
const EDITS: &str = "pages:edits";

/// Each query's last answer, by its name.
type Shown = BTreeMap<&'static str, Option<Value>>;

/// A write, its arguments, the queries that show it in its own turn, and whether [`EDITS`] shows it
/// once the deployment answers.
struct Write {
    name: &'static str,
    args: Value,
    shows: &'static [&'static str],
    edits: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    Online,
    Offline,
    Relaunched,
}

impl Reach {
    const fn name(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Offline => "offline",
            Self::Relaunched => "relaunched offline",
        }
    }
}

/// What the writes of one [`Reach`] left unshown, and what [`EDITS`] showed that it could not know.
#[derive(Default)]
struct Found {
    hidden: Vec<String>,
    early: Vec<String>,
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// `value` without its creation times, which the deployment sets anew.
fn timeless(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut kept = Object::new();
            for (name, field) in fields {
                if &*name != "_creationTime" {
                    kept.insert(name, timeless(field));
                }
            }
            Value::Object(kept)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(timeless).collect()),
        value => value,
    }
}

/// A returned answer: a list's rows, for its cursors are each run's own, or the value.
fn rows(answer: &CoreAnswer) -> Option<Value> {
    let CoreAnswer::Returned { value } = answer else {
        return None;
    };
    let value = timeless(Value::decode(value).ok()?);
    Some(value.get("page").and_then(paged).unwrap_or(value))
}

fn paged(page: &Value) -> Option<Value> {
    matches!(page, Value::Array(_)).then(|| page.clone())
}

struct Stage {
    world: World,
    space: Value,
    parent: Value,
    child: Value,
}

impl Stage {
    /// Alice's space, a page of it and one under that, and her client's queries answered.
    fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let mut world = World::on(Socket::serving(program, "notes", 0)?);
        let mut alice = Peer::new("alice", 1, Driven::apart(pack, dir)?);
        alice.token = token("alice");
        alice.boot()?;
        world.peers.push(alice);
        world.settle()?;
        world.call(
            0,
            CallKind::Mutation,
            "spaces:create",
            &object(&[("kind", text("shared")), ("name", text("Mine"))]),
        )?;
        let space = id(&mut world.socket, "spaces", 0)?;
        let mut made = |parent: Value, title: &str| {
            world.call(
                0,
                CallKind::Mutation,
                "pages:create",
                &object(&[
                    ("space", space.clone()),
                    ("parent", parent),
                    ("after", Value::Null),
                    ("title", text(title)),
                ]),
            )
        };
        let parent = made(Value::Null, "parent")?;
        let child = made(parent.clone(), "child")?;
        let mut stage = Self {
            world,
            space,
            parent,
            child,
        };
        stage.subscribe()?;
        stage.world.settle()?;
        Ok(stage)
    }

    fn watches(&self) -> Vec<(&'static str, Value)> {
        let page = || ("id", self.child.clone());
        let space = || ("space", self.space.clone());
        vec![
            ("pages:get", object(&[page()])),
            ("pages:edited", object(&[page()])),
            (
                "pages:blocks",
                paginated(&[page(), ("parent", Value::Null)]),
            ),
            ("pages:list", paginated(&[space()])),
            (EDITS, paginated(&[space()])),
            (
                "pages:children",
                paginated(&[space(), ("parent", self.parent.clone())]),
            ),
            ("pages:trashed", paginated(&[space()])),
            ("spaces:list", paginated(&[])),
        ]
    }

    fn subscribe(&mut self) -> Result<(), String> {
        let watches = self.watches();
        let peer = self.world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        peer.driven.drive(
            (BASE..)
                .zip(&watches)
                .map(|(watch, (name, args))| CoreInput::Watch {
                    watch,
                    provider,
                    request: request(CallKind::Query, name, args),
                    hosted: true,
                })
                .collect(),
        )
    }

    fn shown(&self) -> Shown {
        let mut last = BTreeMap::new();
        let peer = self.world.peers.first();
        for publication in peer
            .and_then(|peer| peer.driven.published.as_ref())
            .into_iter()
            .flatten()
        {
            for subscriber in &publication.subscribers {
                last.insert(*subscriber, publication.answer.as_ref());
            }
        }
        (BASE..)
            .zip(self.watches())
            .map(|(watch, (name, _))| {
                let answer = last.get(&watch).copied().flatten();
                (name, answer.and_then(rows))
            })
            .collect()
    }

    fn writes(&self) -> Vec<Write> {
        let page = || ("id", self.child.clone());
        let space = || ("space", self.space.clone());
        let first = || ("after", Value::Null);
        let whole = &["pages:get", "pages:edited", "pages:list", "pages:children"];
        let write = |name, args: &[(&str, Value)], shows, edits| Write {
            name,
            args: object(args),
            shows,
            edits,
        };
        vec![
            write(
                "pages:create",
                &[
                    space(),
                    ("parent", self.parent.clone()),
                    first(),
                    ("title", text("new")),
                ],
                &["pages:list", "pages:children"],
                true,
            ),
            write(
                "pages:editTitle",
                &[space(), page(), ("title", text("renamed"))],
                whole,
                true,
            ),
            write("pages:update", &[page(), ("icon", text("x"))], whole, true),
            write(
                "pages:move",
                &[page(), ("parent", Value::Null), first()],
                &["pages:get", "pages:list", "pages:children"],
                false,
            ),
            write(
                "pages:trash",
                &[page()],
                &["pages:get", "pages:list", "pages:children", "pages:trashed"],
                false,
            ),
            write(
                "blocks:insert",
                &[
                    space(),
                    ("page", self.child.clone()),
                    ("parent", Value::Null),
                    first(),
                    ("key", text("block")),
                    ("type", text("paragraph")),
                    ("props", object(&[])),
                    ("text", text("words")),
                ],
                &["pages:blocks", "pages:edited"],
                true,
            ),
        ]
    }

    /// Makes write `at` as `reach` says: what each query showed before it, in its turn and once
    /// the deployment answered it, into `found` where that is not what the write's row says.
    fn wrote(&mut self, at: usize, reach: Reach, found: &mut Found) -> Result<(), String> {
        let write = self.writes().swap_remove(at);
        let before = self.shown();
        if reach != Reach::Online {
            self.world.network(0, false)?;
        }
        let peer = self.world.peers.first_mut().ok_or("no device")?;
        let call = peer.driven.next_call();
        let stand = Stand::Provider {
            provider: peer.provider,
        };
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(CallKind::Mutation, write.name, &write.args)
            },
        }])?;
        let made = format!("{} {}", reach.name(), write.name);
        if peer.driven.settled(call).is_none() {
            found.hidden.push(format!("{made}: its call"));
        }
        if reach == Reach::Relaunched {
            self.world.settle()?;
            self.world.restart_between(0, false, &|_| Ok(()))?;
            self.subscribe()?;
            self.world.settle()?;
        }
        let own = self.shown();
        if reach != Reach::Online {
            self.world.network(0, true)?;
        }
        self.world.settle()?;
        let last = self.shown();
        for query in write.shows {
            if last[query].is_none() || before[query] == last[query] {
                return Err(format!("{made}: {query} never showed it"));
            }
            if own[query] != last[query] {
                found.hidden.push(format!("{made}: {query}"));
            }
        }
        if write.edits {
            if last[EDITS].is_none() || before[EDITS] == last[EDITS] {
                return Err(format!("{made}: {EDITS} never showed it"));
            }
            if own[EDITS] != before[EDITS] {
                found.early.push(made);
            }
        }
        Ok(())
    }
}

fn found(pack: &str, program: &str, dir: &Path) -> Result<Found, String> {
    let mut found = Found::default();
    for reach in [Reach::Online, Reach::Offline, Reach::Relaunched] {
        let mut at = 0;
        loop {
            let dir = dir.join(format!("{}-{at}", reach.name()));
            let mut stage = Stage::open(pack, program, &dir)?;
            if at == stage.writes().len() {
                break;
            }
            stage.wrote(at, reach, &mut found)?;
            at += 1;
        }
    }
    Ok(found)
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale owned <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/owned"),
        PathBuf::from,
    );
    let found = found(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let Found { hidden, early } = match found {
        Ok(found) => found,
        Err(error) => {
            eprintln!("owned: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pass = hidden.is_empty() && early.is_empty();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a device's own write settles and shows in its own turn in every query that returns each row it reads, online, offline and relaunched, beside one that keeps the deployment's answer (docs/spec/queries/watches.yaml, OwnWrites, Unreturned, Landed)",
            "pass": hidden.is_empty(),
            "facts": { "hidden": hidden },
        })
    );
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "pages:edits, whose handler reads blocks it does not return, shows a device's own write only once the deployment answers it, a page made offline having no last edit until then (docs/spec/queries/watches.yaml, Unreturned)",
            "pass": early.is_empty(),
            "facts": { "early": early },
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
