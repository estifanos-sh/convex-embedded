//! `bench-driver trace <trace.json> [plain]`: the outcome domain's Rust port. It replays a trace
//! `lake exe oracle outcome gen` drew (`lean/Oracle/Outcome.lean`) through the device's step
//! (`remote::driver::outcome`), one record's state each, and prints the line
//! `lake exe oracle outcome check` prints for each event: the record, the state its step led to
//! and the step's effects. `plain`, the control, answers every run `merge`: a port that applies a
//! record whatever its run did.

use std::process::ExitCode;

use remote::driver::outcome::{
    Admit, Answer, Effect, Entry, Event, Ran, Receipt, Refusal, State, Verdict, Wire,
};
use remote::push::RejectionCode;
use serde_json::{Value as Json, json};

fn verdict_of(name: &str) -> Option<Verdict> {
    match name {
        "merge" => Some(Verdict::Merge),
        "head" => Some(Verdict::Head),
        "none" => Some(Verdict::None),
        _ => None,
    }
}

fn admit_of(name: &str) -> Option<Admit> {
    if let Some(verdict) = verdict_of(name) {
        return Some(Admit::Receipted(Receipt::Applied(verdict)));
    }
    match name {
        "unbound" => Some(Admit::Unbound),
        "after" => Some(Admit::After),
        "retired" => Some(Admit::Retired),
        "other" => Some(Admit::Other),
        "taken" => Some(Admit::Taken),
        "past" => Some(Admit::Past),
        "behind" => Some(Admit::Behind),
        "sealed" => Some(Admit::Sealed),
        "next" => Some(Admit::Next),
        "rejected" => Some(Admit::Receipted(Receipt::Rejected)),
        "limitExceeded" => Some(Admit::Receipted(Receipt::LimitExceeded)),
        _ => None,
    }
}

fn ran_of(name: &str) -> Option<Ran> {
    if let Some(verdict) = verdict_of(name) {
        return Some(Ran::Wrote(verdict));
    }
    match name {
        "threw" => Some(Ran::Threw),
        "oversized" => Some(Ran::Oversized),
        "limit" => Some(Ran::Limit),
        _ => None,
    }
}

fn event_of(op: &[Json], plain: bool) -> Option<Event> {
    let flag = |at: usize| op.get(at).and_then(Json::as_bool);
    let text = |at: usize| op.get(at).and_then(Json::as_str);
    Some(match text(0)? {
        "send" => Event::Send,
        "ask" => Event::Ask,
        "past" => Event::Past,
        "admit" => Event::Admit(admit_of(text(2)?)?),
        "ran" if plain => Event::Ran(Ran::Wrote(Verdict::Merge)),
        "ran" => Event::Ran(ran_of(text(2)?)?),
        "hold" => Event::Hold,
        "pass" => Event::Pass,
        "deliver" => Event::Deliver { gap: flag(2)? },
        "lose" => Event::Lose,
        "fail" => Event::Fail { alone: flag(2)? },
        "refused" => Event::Refused(refusal_of(text(2)?)?),
        "close" => Event::Close { alone: flag(2)? },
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

fn refusal_of(refusal: &str) -> Option<Refusal> {
    Some(match refusal {
        "rejected" => Refusal::Rejected,
        "limitExceeded" => Refusal::LimitExceeded,
        _ => return None,
    })
}

const fn refusal_json(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Rejected => "rejected",
        Refusal::LimitExceeded => "limitExceeded",
    }
}

const fn code_json(code: RejectionCode) -> &'static str {
    match code {
        RejectionCode::Rejected => "rejected",
        RejectionCode::Inadmissible(_) => "inadmissible",
        RejectionCode::Reclaimed => "reclaimed",
    }
}

fn answer_json(answer: Answer) -> Json {
    match answer {
        Answer::Applied(verdict) => json!(["applied", verdict_json(verdict)]),
        Answer::Refused(code) => json!(["refused", code_json(code)]),
        Answer::Acked => json!("acked"),
        Answer::OutOfOrder => json!("outOfOrder"),
        Answer::Clock => json!("clock"),
        Answer::Unbound => json!("unbound"),
        Answer::Taken => json!("taken"),
        Answer::Held => json!("held"),
    }
}

fn entry_json(entry: Entry) -> Json {
    match entry {
        Entry::Pushed => json!("pushed"),
        Entry::Asked => json!("asked"),
        Entry::Stub(refusal) => json!(["stub", refusal_json(refusal)]),
        Entry::Oversize => json!("oversize"),
    }
}

fn state_json(state: State) -> Json {
    match state {
        State::Queued => json!("queued"),
        State::Stub(refusal) => json!(["stub", refusal_json(refusal)]),
        State::Wire(entry, Wire::Sent) => json!(["sent", entry_json(entry)]),
        State::Wire(entry, Wire::Live) => json!(["live", entry_json(entry)]),
        State::Wire(entry, Wire::Answered(answer)) => {
            json!(["answered", entry_json(entry), answer_json(answer)])
        }
        State::Applied(verdict) => json!(["applied", verdict_json(verdict)]),
        State::Refused(code) => json!(["refused", code_json(code)]),
        State::Forgotten => json!("forgotten"),
        State::Ended => json!("ended"),
        State::Parked => json!("parked"),
    }
}

fn effect_json(effect: Effect) -> Json {
    match effect {
        Effect::Apply(verdict) => json!(["apply", verdict_json(verdict)]),
        Effect::Archive(code) => json!(["archive", code_json(code)]),
        Effect::Answer(answer) => json!(["answer", answer_json(answer)]),
        Effect::Receipted => json!("receipted"),
        Effect::Clocked => json!("clocked"),
        Effect::Refuse(code) => json!(["refuse", code_json(code)]),
        Effect::Asks => json!("ask"),
        Effect::Admitted => json!("admitted"),
        Effect::Receipt => json!("receipt"),
        Effect::Reclaim => json!("reclaim"),
        Effect::Remint => json!("remint"),
        Effect::Reclock => json!("reclock"),
        Effect::Resend => json!("resend"),
        Effect::Unbind => json!("unbind"),
        Effect::Unask => json!("unask"),
        Effect::Forget => json!("forget"),
        Effect::Stubbed => json!("stub"),
        Effect::Oversize => json!("oversize"),
        Effect::Push => json!("push"),
        Effect::Halve => json!("halve"),
        Effect::End => json!("end"),
        Effect::Replayed => json!("replay"),
        Effect::Renamed => json!("rename"),
        Effect::Owe => json!("owe"),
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
        let record = op
            .get(1)
            .and_then(Json::as_u64)
            .and_then(|record| usize::try_from(record).ok())
            .ok_or("an op naming no record")?;
        let event = event_of(op, plain).ok_or("an op the port cannot read")?;
        if states.len() <= record {
            states.resize(record + 1, State::Queued);
        }
        let (state, effects) = states[record].step(event);
        states[record] = state;
        let line = json!({
            "step": step,
            "record": record,
            "state": state_json(state),
            "effects": effects.iter().map(effect_json).collect::<Vec<_>>(),
        });
        println!("{line}");
    }
    Ok(())
}

pub fn run(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("usage: bench-driver trace <trace.json> [plain]");
        return ExitCode::FAILURE;
    };
    match replay(path, args.get(1).map(String::as_str) == Some("plain")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("trace: {error}");
            ExitCode::FAILURE
        }
    }
}
