//! `bench-peer trace <trace.json> [plain]`: the peer domain's Rust port. It replays a trace
//! `lake exe oracle peer gen` drew (`lean/Oracle/Peer.lean`) through the link's step
//! (`endpoint::peer`), one link's state each, and prints the line `lake exe oracle peer check`
//! prints for each op: the link, the state its step led to and the step's effects. `plain`, the
//! control, admits every opened link as a member's: a port that links whatever opens.

use std::process::ExitCode;

use endpoint::Ended;
use endpoint::peer::{Admit, Connected, Effect, Event, Fault, Hello, Side, State};
use serde_json::{Value as Json, json};

fn side_of(name: &str) -> Option<Side> {
    Some(match name {
        "dialed" => Side::Dialed,
        "accepted" => Side::Accepted,
        _ => return None,
    })
}

fn connected_of(name: &str) -> Option<Connected> {
    Some(match name {
        "unproven" => Connected::Unproven,
        "short" => Connected::Short,
        "discarded" => Connected::Discarded,
        "rewound" => Connected::Rewound,
        "proven" => Connected::Proven,
        _ => return None,
    })
}

fn admit_of(name: &str) -> Option<Admit> {
    Some(match name {
        "spare" => Admit::Spare,
        "stranger" => Admit::Stranger,
        "exiled" => Admit::Exiled,
        "member" => Admit::Member,
        _ => return None,
    })
}

fn hello_of(name: &str) -> Option<Hello> {
    Some(match name {
        "forked" => Hello::Forked,
        "held" => Hello::Held,
        _ => return None,
    })
}

fn fault_of(name: &str) -> Option<Fault> {
    Some(match name {
        "forged" => Fault::Forged,
        "oversize" => Fault::Oversize,
        "garbled" => Fault::Garbled,
        _ => return None,
    })
}

/// An op: a link's start on its side, or an event.
enum Op {
    Start(Side),
    Event(Event),
}

fn op_of(op: &[Json], plain: bool) -> Option<Op> {
    let text = |at: usize| op.get(at).and_then(Json::as_str);
    Some(match text(0)? {
        "start" => Op::Start(side_of(text(2)?)?),
        "connected" => Op::Event(Event::Connected(connected_of(text(2)?)?)),
        "confirmed" => Op::Event(Event::Confirmed),
        "admit" if plain => Op::Event(Event::Admit(Admit::Member)),
        "admit" => Op::Event(Event::Admit(admit_of(text(2)?)?)),
        "hello" => Op::Event(Event::Hello(hello_of(text(2)?)?)),
        "fault" => Op::Event(Event::Fault(fault_of(text(2)?)?)),
        "removed" => Op::Event(Event::Removed),
        "supersede" => Op::Event(Event::Supersede),
        "shut" => Op::Event(Event::Shut),
        "ended" => Op::Event(Event::Ended(Ended::decode(text(2)?)?)),
        _ => return None,
    })
}

const fn side_name(side: Side) -> &'static str {
    match side {
        Side::Dialed => "dialed",
        Side::Accepted => "accepted",
    }
}

fn state_json(state: State) -> Json {
    match state {
        State::Handshake(side) => json!(["handshake", side_name(side)]),
        State::Withheld => json!("withheld"),
        State::Opened(side) => json!(["opened", side_name(side)]),
        State::Refusing => json!("refusing"),
        State::Linked => json!("linked"),
        State::Greeted => json!("greeted"),
        State::Leaving => json!("leaving"),
        State::Orphan => json!("orphan"),
        State::Ended => json!("ended"),
        State::Dropped => json!("dropped"),
    }
}

fn effect_json(effect: Effect) -> Json {
    match effect {
        Effect::Refuse(refusal) => json!(["refuse", refusal.name()]),
        Effect::Lose => json!("lose"),
        Effect::Rewind => json!("rewind"),
        Effect::Open => json!("open"),
        Effect::Ended(ended) => json!(["ended", ended.name()]),
        Effect::Report(refusal) => json!(["report", refusal.name()]),
        Effect::Close => json!("close"),
        Effect::Count => json!("count"),
        Effect::Uncount => json!("uncount"),
        Effect::Hello => json!("hello"),
        Effect::Replay => json!("replay"),
        Effect::Part => json!("part"),
        Effect::Undial => json!("undial"),
    }
}

fn replay(path: &str, plain: bool) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let trace: Json = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let ops = trace
        .get("ops")
        .and_then(Json::as_array)
        .ok_or("the trace holds no ops")?;
    let mut states: Vec<State> = Vec::new();
    for (step, op) in ops.iter().enumerate() {
        let op = op.as_array().ok_or("an op that is not a list")?;
        let link = op
            .get(1)
            .and_then(Json::as_u64)
            .and_then(|link| usize::try_from(link).ok())
            .ok_or("an op naming no link")?;
        let op = op_of(op, plain).ok_or("an op the port cannot read")?;
        if states.len() <= link {
            states.resize(link + 1, State::Handshake(Side::Dialed));
        }
        let (state, effects) = match op {
            Op::Start(side) => (State::Handshake(side), Vec::new()),
            Op::Event(event) => {
                let (state, effects) = states[link].step(event);
                (state, effects.iter().map(effect_json).collect())
            }
        };
        states[link] = state;
        let printed = json!({
            "step": step,
            "link": link,
            "state": state_json(state),
            "effects": effects,
        });
        println!("{printed}");
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("usage: bench-peer trace <trace.json> [plain]");
        return ExitCode::FAILURE;
    };
    match replay(path, args.get(1).map(String::as_str) == Some("plain")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("peer: {error}");
            ExitCode::FAILURE
        }
    }
}
