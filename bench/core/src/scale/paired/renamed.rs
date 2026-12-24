//! `renamed <notes pack> <socket> [dir]`: Bob's app reopens on a page Alice typed into while it was
//! closed, and his device's session is named again while it reads the text she wrote: his token
//! source renews his token, as every source is asked to once the deployment confirms a cached one
//! (docs/spec/sync/auth/switch.yaml, Refetch), his socket is lost, or another account signs in.
//! Whatever comes between that read and its answer, and whether it answers the text, refuses the
//! row or fails, every watch of his page answers once the world is quiet
//! (docs/spec/queries/watches.yaml, Late), the block Alice adds next shows, and Alice's text never reaches the other account.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::exact;
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::Value;

use super::followed::typing;
use super::spaced::{BLOCKS, PAGE, SPACE, showing, space, within};
use super::{ISSUER, World, jwt, object, token};
use crate::scale::scratch;

const BOB: usize = 1;
/// The turns Bob's device may take before it asks for the text it lacks.
const TURNS: usize = 2_000;
const TYPED: &str = "typed while bob was away";
/// The block Alice adds to the page once Bob's device has its answer.
const ADDED: &str = "added";

/// What befalls Bob's session between his read of the text and its answer.
#[derive(Clone, Copy)]
enum Befalls {
    /// His source answers the deployment's forced refetch with a later token of his.
    Renewed,
    /// His socket closes, no answer of the read heard.
    Lost,
    /// He dials again and asks for the text again.
    Asked,
}

/// How the deployment answers the read.
#[derive(Clone, Copy)]
enum Answers {
    Text,
    Refused,
    Failed,
}

const CASES: [(&str, &[Befalls], Answers); 9] = [
    ("nothing", &[], Answers::Text),
    ("a renewed token", &[Befalls::Renewed], Answers::Text),
    (
        "a renewed token, then a lost socket",
        &[Befalls::Renewed, Befalls::Lost, Befalls::Asked],
        Answers::Text,
    ),
    (
        "a lost socket, his token renewed before the next opens",
        &[Befalls::Lost, Befalls::Renewed, Befalls::Asked],
        Answers::Text,
    ),
    (
        "a lost socket, his token renewed after the next opens",
        &[Befalls::Lost, Befalls::Asked, Befalls::Renewed],
        Answers::Text,
    ),
    ("nothing, the row refused", &[], Answers::Refused),
    (
        "a renewed token, the row refused",
        &[Befalls::Renewed],
        Answers::Refused,
    ),
    ("nothing, the read failed", &[], Answers::Failed),
    (
        "a renewed token, the read failed",
        &[Befalls::Renewed],
        Answers::Failed,
    ),
];

/// Bob's device, reopened, between its read of the text and its answer.
struct Away {
    world: World,
    /// The space and its page.
    room: [Value; 2],
    /// The forced token read his host has not answered.
    forced: Option<u32>,
    /// The answers his socket still carries.
    carried: Vec<CoreInput<'static>>,
}

/// Which of the device's reads of the text its socket holds.
#[derive(Clone, Copy)]
enum Read {
    /// One it asks once its pages answered naming the text it lacks, its page answered no more.
    Paged,
    /// One it asks again on another socket, beside its pages.
    Again,
}

/// Whether `effect` asks the text as `read` says.
fn follows(effect: &CoreEffect, read: Read) -> bool {
    let CoreEffect::Send { message, .. } = effect else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(message).is_ok_and(|frame| {
        let adds = || frame["modifications"].as_array().into_iter().flatten();
        adds().any(|add| add["args"][0]["request"]["kind"] == "follow")
            && (matches!(read, Read::Again)
                || !adds().any(|add| {
                    (add["udfPath"].as_str()).is_some_and(|path| path.ends_with("pages:blocks"))
                }))
    })
}

/// `input` with each follow row it answers refused, or the read failed whole.
fn answering(input: CoreInput<'static>, answers: Answers) -> CoreInput<'static> {
    let CoreInput::Frame { socket, text } = input else {
        return input;
    };
    let Ok(mut frame) = serde_json::from_str::<serde_json::Value>(&text) else {
        return CoreInput::Frame { socket, text };
    };
    for change in frame["modifications"].as_array_mut().into_iter().flatten() {
        if !change["value"]["follow"].is_array() {
            continue;
        }
        match answers {
            Answers::Text => {}
            Answers::Refused => {
                let rows = change["value"]["follow"].as_array_mut();
                for field in rows
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_array_mut)
                    .flatten()
                {
                    *field = serde_json::json!({
                        "kind": "refused",
                        "refusal": "capabilityForeign",
                    });
                }
            }
            Answers::Failed => {
                *change = serde_json::json!({
                    "type": "QueryFailed",
                    "queryId": change["queryId"],
                    "errorMessage": "Server Error",
                    "logLines": [],
                    "journal": null,
                });
            }
        }
    }
    CoreInput::Frame {
        socket,
        text: frame.to_string().into(),
    }
}

impl Away {
    /// Alice types into her block while Bob's app is closed, and his app opens again on the page.
    fn open(pack: &str, program: &str, dir: &Path) -> Result<Self, String> {
        let (mut world, room, blocks) = space(pack, program, dir, 0)?;
        let page = within(&mut world.socket, "pages", "space", &room)?;
        world.network(BOB, false)?;
        let [block, _] = &blocks;
        world.call(
            0,
            CallKind::Mutation,
            "blocks:type",
            &typing(&room, block, "", TYPED),
        )?;
        world.relaunched(BOB, true, &mut |mut driven| {
            driven.relaunch_between(true, &|_| Ok(()))?;
            Ok(driven)
        })?;
        world.peer_mut(BOB)?.driven.published = Some(Vec::new());
        showing(&mut world, BOB, &room, &page)?;
        let mut away = Self {
            world,
            room: [room, page],
            forced: None,
            carried: Vec::new(),
        };
        away.ask(Read::Paged)?;
        Ok(away)
    }

    /// Bob's device takes its turns until it asks for the text it lacks, which the deployment
    /// answers and his socket still carries.
    fn ask(&mut self, read: Read) -> Result<(), String> {
        for _ in 0..TURNS {
            let world = &mut self.world;
            let peer = world.peers.get_mut(BOB).ok_or("no bob")?;
            let mut heard = Vec::new();
            for effect in peer.driven.heard.iter_mut().flat_map(std::mem::take) {
                match effect {
                    CoreEffect::Auth {
                        op,
                        force_refresh_token: true,
                        ..
                    } => self.forced = Some(op),
                    effect => heard.push(effect),
                }
            }
            peer.driven.heard = Some(heard);
            let Some(effect) = peer.driven.wire.first() else {
                if world.serve(BOB)? || world.reconnect(&mut [true, false])? {
                    continue;
                }
                return Err("bob's device never asked for the text".to_owned());
            };
            world.socket.seat(peer.session);
            if follows(effect, read) {
                self.carried = world
                    .socket
                    .answering_late(&mut peer.driven, &|kind| kind == "query")?;
                return Ok(());
            }
            if let CoreEffect::Connect { socket, .. } = effect {
                peer.socket = Some(*socket);
            }
            world.socket.step(&mut peer.driven)?;
        }
        Err(format!("bob's device asked for no text in {TURNS} turns"))
    }

    fn befall(&mut self, befalls: Befalls) -> Result<(), String> {
        let peer = self.world.peer_mut(BOB)?;
        match befalls {
            Befalls::Renewed => {
                let op = self
                    .forced
                    .take()
                    .ok_or("the core asked no renewed token")?;
                let renewed = jwt(&format!(
                    r#"{{"iss":"{ISSUER}","sub":"session-bob","iat":1}}"#
                ));
                let answer = peer.answer(op, peer.provider, Some(&renewed));
                peer.driven.drive(vec![answer])
            }
            Befalls::Lost => {
                self.carried.clear();
                peer.driven.wire.clear();
                let socket = peer.socket.take().ok_or("bob holds no socket")?;
                peer.driven.drive(vec![CoreInput::Closed {
                    socket,
                    reason: "reset".to_owned(),
                    code: None,
                }])
            }
            Befalls::Asked => self.ask(Read::Again),
        }
    }

    /// Bob's socket carries the answers it held, `answers` in place of the read's, and the world
    /// goes quiet.
    fn answered(&mut self, answers: Answers) -> Result<(), String> {
        let carried = std::mem::take(&mut self.carried)
            .into_iter()
            .map(|input| answering(input, answers))
            .collect();
        self.world.peer_mut(BOB)?.driven.drive(carried)?;
        self.world.settle()
    }

    /// Alice adds a block beside the one whose text was read.
    fn added(&mut self) -> Result<(), String> {
        let [space, page] = self.room.clone();
        self.world.call(
            0,
            CallKind::Mutation,
            "blocks:insert",
            &object(&[
                ("space", space),
                ("page", page),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("key", Value::String(ADDED.to_owned())),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String(String::new())),
            ]),
        )?;
        Ok(())
    }

    /// Bob's token source signs in as `user`.
    fn source(&mut self, user: &str) -> Result<(), String> {
        let peer = self.world.peer_mut(BOB)?;
        peer.token = token(user);
        let call = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Auth {
            call,
            provider: peer.provider,
            source: true,
            fresh: true,
        }])
    }

    /// The watches of Bob's page among those published since `from` with an answer, and whether
    /// any published since then held `text`.
    fn shown(&self, from: usize, text: &str) -> Result<([bool; 3], bool), String> {
        let published = self.world.peer(BOB)?.driven.published.as_deref();
        let since = published
            .and_then(|all| all.get(from..))
            .unwrap_or_default();
        let answered = [SPACE, PAGE, BLOCKS].map(|watch| {
            since.iter().any(|publication| {
                publication.answer.is_some() && publication.subscribers.contains(&watch)
            })
        });
        let held = since.iter().any(|publication| {
            matches!(&publication.answer, Some(CoreAnswer::Returned { value })
                if Value::decode(value).is_ok_and(|answer| format!("{answer:?}").contains(text)))
        });
        Ok((answered, held))
    }

    fn published(&self) -> Result<usize, String> {
        let published = self.world.peer(BOB)?.driven.published.as_ref();
        Ok(published.map_or(0, Vec::len))
    }
}

/// The watches `answered` leaves waiting, by name.
fn waiting(answered: [bool; 3]) -> Vec<&'static str> {
    ["spaces:get", "pages:get", "pages:blocks"]
        .into_iter()
        .zip(answered)
        .filter_map(|(name, answered)| (!answered).then_some(name))
        .collect()
}

/// The faults of one case, none when every watch answered and showed the text that landed.
fn faults(away: &mut Away, befalls: &[Befalls], answers: Answers) -> Result<Vec<String>, String> {
    for befalls in befalls {
        away.befall(*befalls)?;
    }
    away.answered(answers)?;
    let (answered, typed) = away.shown(0, TYPED)?;
    let mut faults: Vec<String> = waiting(answered)
        .into_iter()
        .map(|name| format!("{name} never answered"))
        .collect();
    if matches!(answers, Answers::Text) && !typed {
        faults.push("no answer showed alice's text".to_owned());
    }
    let before = away.published()?;
    away.added()?;
    if !away.shown(before, ADDED)?.1 {
        faults.push("the block alice added next never showed".to_owned());
    }
    Ok(faults)
}

/// Another account signs in on Bob's device before the read answers, and Bob signs in again.
fn switched(away: &mut Away) -> Result<Vec<String>, String> {
    let before = away.published()?;
    away.source("carol")?;
    away.answered(Answers::Text)?;
    let (answered, leaked) = away.shown(before, TYPED)?;
    let mut faults: Vec<String> = waiting(answered)
        .into_iter()
        .map(|name| format!("carol's {name} never answered"))
        .collect();
    if leaked {
        faults.push("carol was shown alice's text".to_owned());
    }
    let before = away.published()?;
    away.source("bob")?;
    away.world.settle()?;
    let (answered, typed) = away.shown(before, TYPED)?;
    faults.extend(
        waiting(answered)
            .into_iter()
            .map(|name| format!("bob's {name} never answered once he was back")),
    );
    if !typed {
        faults.push("bob was not shown alice's text once he was back".to_owned());
    }
    Ok(faults)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale renamed <notes pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "renamed");
    let held = |name: &str, case: &dyn Fn(&mut Away) -> Result<Vec<String>, String>| {
        let at = dir.join(name.replace([' ', ','], "-"));
        let ran = Away::open(pack, program, &at).and_then(|mut away| {
            let faults = case(&mut away);
            away.world.socket.close();
            faults
        });
        let faults = ran.unwrap_or_else(|error| vec![error]);
        for fault in &faults {
            eprintln!("renamed, {name}: {fault}");
        }
        exact(
            "core renamed session",
            &format!(
                "watches left waiting or shown wrong, between a text's read and its answer {name}"
            ),
            "faults",
            faults.len() as u64,
            0,
        )
    };
    let mut kept = true;
    for (name, befalls, answers) in CASES {
        kept &= held(name, &|away| faults(away, befalls, answers));
    }
    kept &= held("another account's sign-in", &switched);
    if kept {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
