//! `bench-driver outcome <oracle> <trace.json> [plain]`: the outcome domain's Rust port. It replays
//! a trace `oracle outcome gen` drew (`lean/Oracle/Outcome.lean`) through the device's step
//! (`remote::driver::outcome`), one record's state each, and prints the line `oracle outcome
//! check` prints for each event: the record, the state its step led to and the step's effects.
//! The device steps only the events it meets (docs/spec/sync/remote.yaml, Stepped), and only from
//! a state it holds: a record the deployment admitted and has not answered is the deployment's.
//! Every other event's line, and the state it leads to, is the oracle's, read from `<oracle>`'s
//! run of the same trace, so each device step is checked from the state the deployment left.
//! `plain`, the control, delivers every answer with its gap turned over: a port that forgets a
//! record whatever its call's front held.

use std::process::{Command, ExitCode};

use remote::driver::outcome::{Answer, Effect, Entry, Event, Refusal, State, Verdict, Wire};
use remote::push::RejectionCode;
use serde_json::{Value as Json, json};

/// What the walker holds of a record: the device's state, or its run the deployment holds.
#[derive(Clone, Copy)]
enum Held {
    Device(State),
    Live,
}

fn event_of(op: &[Json], plain: bool) -> Option<Event> {
    Some(match op.first().and_then(Json::as_str)? {
        "send" => Event::Send,
        "ask" => Event::Ask,
        "past" => Event::Past,
        "resealed" => Event::Resealed,
        "deliver" => Event::Deliver {
            gap: op.get(2).and_then(Json::as_bool)? != plain,
        },
        "fail" => Event::Fail,
        "replay" => Event::Replay,
        "rotate" => Event::Rotate,
        _ => return None,
    })
}

const fn verdict_json(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Merge => "merge",
        Verdict::Head => "head",
        Verdict::None => "none",
    }
}

fn verdict_of(json: &Json) -> Option<Verdict> {
    match json.as_str()? {
        "merge" => Some(Verdict::Merge),
        "head" => Some(Verdict::Head),
        "none" => Some(Verdict::None),
        _ => None,
    }
}

const fn code_json(code: RejectionCode) -> &'static str {
    match code {
        RejectionCode::Rejected => "rejected",
        RejectionCode::Inadmissible(_) => "inadmissible",
        RejectionCode::Reclaimed => "reclaimed",
    }
}

fn code_of(json: &Json) -> Option<RejectionCode> {
    match json.as_str()? {
        "rejected" => Some(RejectionCode::Rejected),
        "inadmissible" => Some(RejectionCode::Inadmissible(storage::Refusal::LimitExceeded)),
        "reclaimed" => Some(RejectionCode::Reclaimed),
        _ => None,
    }
}

const fn refusal_json(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Rejected => "rejected",
        Refusal::LimitExceeded => "limitExceeded",
    }
}

fn refusal_of(json: &Json) -> Option<Refusal> {
    match json.as_str()? {
        "rejected" => Some(Refusal::Rejected),
        "limitExceeded" => Some(Refusal::LimitExceeded),
        _ => None,
    }
}

fn answer_json(answer: Answer) -> Json {
    match answer {
        Answer::Applied(verdict) => json!(["applied", verdict_json(verdict)]),
        Answer::Refused(code) => json!(["refused", code_json(code)]),
        Answer::Acked => json!("acked"),
        Answer::OutOfOrder => json!("outOfOrder"),
        Answer::Failed(refusal) => json!(["failed", refusal_json(refusal)]),
        Answer::Clock => json!("clock"),
        Answer::Unbound => json!("unbound"),
        Answer::Taken => json!("taken"),
        Answer::Stale => json!("stale"),
        Answer::Reseal => json!("reseal"),
        Answer::Filed => json!("filed"),
    }
}

fn answer_of(json: &Json) -> Option<Answer> {
    if let Some([kind, value]) = json.as_array().map(Vec::as_slice) {
        return match kind.as_str()? {
            "applied" => verdict_of(value).map(Answer::Applied),
            "refused" => code_of(value).map(Answer::Refused),
            "failed" => refusal_of(value).map(Answer::Failed),
            _ => None,
        };
    }
    match json.as_str()? {
        "acked" => Some(Answer::Acked),
        "outOfOrder" => Some(Answer::OutOfOrder),
        "clock" => Some(Answer::Clock),
        "unbound" => Some(Answer::Unbound),
        "taken" => Some(Answer::Taken),
        "stale" => Some(Answer::Stale),
        "reseal" => Some(Answer::Reseal),
        "filed" => Some(Answer::Filed),
        _ => None,
    }
}

fn entry_json(entry: Entry) -> Json {
    match entry {
        Entry::Pushed => json!("pushed"),
        Entry::Asked => json!("asked"),
        Entry::Stub(refusal) => json!(["stub", refusal_json(refusal)]),
        Entry::Unfiled(refusal) => json!(["unfiled", refusal_json(refusal)]),
        Entry::Oversize => json!("oversize"),
        Entry::Prepared => json!("prepared"),
    }
}

fn entry_of(json: &Json) -> Option<Entry> {
    if let Some([kind, refusal]) = json.as_array().map(Vec::as_slice) {
        let refusal = refusal_of(refusal)?;
        return match kind.as_str()? {
            "stub" => Some(Entry::Stub(refusal)),
            "unfiled" => Some(Entry::Unfiled(refusal)),
            _ => None,
        };
    }
    match json.as_str()? {
        "pushed" => Some(Entry::Pushed),
        "asked" => Some(Entry::Asked),
        "oversize" => Some(Entry::Oversize),
        "prepared" => Some(Entry::Prepared),
        _ => None,
    }
}

fn state_json(state: State) -> Json {
    match state {
        State::Queued => json!("queued"),
        State::Stub(refusal) => json!(["stub", refusal_json(refusal)]),
        State::Unfiled(refusal) => json!(["unfiled", refusal_json(refusal)]),
        State::Wire(entry, Wire::Sent) => json!(["sent", entry_json(entry)]),
        State::Wire(entry, Wire::Answered(answer)) => {
            json!(["answered", entry_json(entry), answer_json(answer)])
        }
        State::Applied(verdict) => json!(["applied", verdict_json(verdict)]),
        State::Refused(code) => json!(["refused", code_json(code)]),
        State::Forgotten => json!("forgotten"),
        State::Ended => json!("ended"),
        State::Prepared => json!("prepared"),
        State::Unloaded => json!("unloaded"),
    }
}

fn held_of(json: &Json) -> Option<Held> {
    let device = |state| Some(Held::Device(state));
    if let Some(parts) = json.as_array() {
        let at = |index: usize| parts.get(index).unwrap_or(&Json::Null);
        return match at(0).as_str()? {
            "stub" => device(State::Stub(refusal_of(at(1))?)),
            "unfiled" => device(State::Unfiled(refusal_of(at(1))?)),
            "sent" => device(State::Wire(entry_of(at(1))?, Wire::Sent)),
            "live" => entry_of(at(1)).map(|_| Held::Live),
            "answered" => device(State::Wire(
                entry_of(at(1))?,
                Wire::Answered(answer_of(at(2))?),
            )),
            "applied" => device(State::Applied(verdict_of(at(1))?)),
            "refused" => device(State::Refused(code_of(at(1))?)),
            _ => None,
        };
    }
    match json.as_str()? {
        "queued" => device(State::Queued),
        "forgotten" => device(State::Forgotten),
        "ended" => device(State::Ended),
        "prepared" => device(State::Prepared),
        "unloaded" => device(State::Unloaded),
        _ => None,
    }
}

fn effect_json(effect: Effect) -> Json {
    match effect {
        Effect::Apply(verdict) => json!(["apply", verdict_json(verdict)]),
        Effect::Archive(code) => json!(["archive", code_json(code)]),
        Effect::Reclaim => json!("reclaim"),
        Effect::Remint => json!("remint"),
        Effect::Reclock => json!("reclock"),
        Effect::Resend => json!("resend"),
        Effect::Unbind => json!("unbind"),
        Effect::Unask => json!("unask"),
        Effect::Forget => json!("forget"),
        Effect::Stubbed => json!("stub"),
        Effect::File => json!("file"),
        Effect::Asks => json!("ask"),
        Effect::Oversize => json!("oversize"),
        Effect::Push => json!("push"),
        Effect::End => json!("end"),
        Effect::Replayed => json!("replay"),
        Effect::Renamed => json!("rename"),
        Effect::Prepare => json!("prepare"),
        Effect::Prepares => json!("prepares"),
        Effect::Reseal => json!("reseal"),
        Effect::Reask => json!("reask"),
    }
}

fn replay(oracle: &str, path: &str, plain: bool) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let trace: Json = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let ops = trace
        .get("ops")
        .and_then(Json::as_array)
        .ok_or("the trace holds no ops")?;
    let ran = Command::new(oracle)
        .args(["outcome", "check", path])
        .output()
        .map_err(|error| error.to_string())?;
    if !ran.status.success() {
        return Err("the oracle refused the trace".to_owned());
    }
    let lines = String::from_utf8(ran.stdout).map_err(|error| error.to_string())?;
    let mut lines = lines.lines();
    let mut held: Vec<Held> = Vec::new();
    for (step, op) in ops.iter().enumerate() {
        let oracle_line = lines.next().ok_or("the oracle printed fewer lines")?;
        let op = op.as_array().ok_or("an op that is not a list")?;
        let record = op
            .get(1)
            .and_then(Json::as_u64)
            .and_then(|record| usize::try_from(record).ok())
            .ok_or("an op naming no record")?;
        if held.len() <= record {
            held.resize(record + 1, Held::Device(State::Queued));
        }
        if let (Held::Device(state), Some(event)) = (held[record], event_of(op, plain)) {
            let (state, effects) = state.step(event);
            held[record] = Held::Device(state);
            let line = json!({
                "step": step,
                "record": record,
                "state": state_json(state),
                "effects": effects.iter().map(effect_json).collect::<Vec<_>>(),
            });
            println!("{line}");
            continue;
        }
        let line: Json = serde_json::from_str(oracle_line).map_err(|error| error.to_string())?;
        held[record] = line
            .get("state")
            .and_then(held_of)
            .ok_or("an oracle state the device has no name for")?;
        println!("{oracle_line}");
    }
    Ok(())
}

pub fn run(args: &[String]) -> ExitCode {
    let (Some(oracle), Some(path)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-driver outcome <oracle> <trace.json> [plain]");
        return ExitCode::FAILURE;
    };
    match replay(
        oracle,
        path,
        args.get(2).map(String::as_str) == Some("plain"),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("outcome: {error}");
            ExitCode::FAILURE
        }
    }
}
