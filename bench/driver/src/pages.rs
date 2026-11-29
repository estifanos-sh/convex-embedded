//! `bench-driver pages <trace.json> [plain]`: the pages domain's Rust port. It replays a trace
//! `lake exe oracle pages gen` drew (`lean/Oracle/Pages.lean`) through the device's step
//! (`remote::driver::pages`), one page's state each, and prints the line
//! `lake exe oracle pages check` prints for each event: the page, the state its step led to and
//! the step's effects. `plain`, the control, names every fetched answer `other`: a port that takes
//! up whatever its page holds.

use std::process::ExitCode;

use remote::driver::pages::{Answer, Effect, Event, Kept, Names, Part, Read, Rel, Seen, State};
use serde_json::{Value as Json, json};

fn read_of(name: &str) -> Option<Read> {
    Some(match name {
        "pieces" => Read::Pieces,
        "refused" => Read::Refused,
        "owed" => Read::Owed,
        "moved" => Read::Moved,
        "same" => Read::Same,
        "rows" => Read::Rows,
        "whole" => Read::Whole,
        _ => return None,
    })
}

fn seen_of(name: &str) -> Option<Seen> {
    Some(match name {
        "off" => Seen::Off,
        "drifted" => Seen::Drifted,
        "taken" => Seen::Taken,
        "fenced" => Seen::Fenced,
        "opened" => Seen::Opened,
        "drifts" => Seen::Drifts,
        "names" => Seen::Names,
        _ => return None,
    })
}

fn answer_of(name: &str) -> Option<Answer> {
    Some(match name {
        "split" => Answer::Split,
        "refused" => Answer::Refused,
        "holds" => Answer::Holds,
        "stands" => Answer::Rows(Part::Stands),
        "whole" => Answer::Rows(Part::Whole),
        _ => return None,
    })
}

fn names_of(name: &str) -> Option<Names> {
    Some(match name {
        "refused" => Names::Refused,
        "refusing" => Names::Refusing,
        "held" => Names::Held,
        "other" => Names::Other,
        _ => return None,
    })
}

fn event_of(op: &[Json], plain: bool) -> Option<Event> {
    let text = |at: usize| op.get(at).and_then(Json::as_str);
    Some(match text(0)? {
        "read" => Event::Read(read_of(text(2)?)?),
        "see" => Event::See(seen_of(text(2)?)?),
        "take" if plain => Event::Take(answer_of(text(2)?)?, Names::Other),
        "take" => Event::Take(answer_of(text(2)?)?, names_of(text(3)?)?),
        "desync" => Event::Desync,
        "reach" => Event::Reach,
        "watch" => Event::Watch,
        "lands" => Event::Lands,
        "ran" => Event::Ran,
        "land" => Event::Land,
        "untake" => Event::Untake,
        "discard" => Event::Discard,
        "refuse" => Event::Refuse,
        _ => return None,
    })
}

const fn answer_name(answer: Answer) -> &'static str {
    match answer {
        Answer::Split => "split",
        Answer::Refused => "refused",
        Answer::Holds => "holds",
        Answer::Rows(Part::Stands) => "stands",
        Answer::Rows(Part::Whole) => "whole",
    }
}

fn state_json(state: State) -> Json {
    match state {
        State::Watched => json!("watched"),
        State::Answered => json!("answered"),
        State::Fetched(Rel::Drifts) => json!(["fetched", "drifts"]),
        State::Fetched(Rel::Names) => json!(["fetched", "names"]),
        State::Fenced => json!("fenced"),
        State::Rewatch => json!("rewatch"),
        State::Reopened => json!("reopened"),
        State::Rerun => json!("rerun"),
        State::Desynced => json!("desynced"),
        State::Staged => json!("staged"),
    }
}

fn effect_json(effect: Effect) -> Json {
    match effect {
        Effect::Answer(answer) => json!(["answer", answer_name(answer)]),
        Effect::Take(Kept::Standing) => json!(["take", "standing"]),
        Effect::Take(Kept::Asked) => json!(["take", "asked"]),
        Effect::Rewatch => json!("rewatch"),
        Effect::Fence => json!("fence"),
        Effect::Reopen => json!("reopen"),
        Effect::Unrefuse => json!("unrefuse"),
        Effect::Unfollow => json!("unfollow"),
        Effect::Took => json!("took"),
        Effect::Lapse => json!("lapse"),
        Effect::Rerun => json!("rerun"),
        Effect::Desync => json!("desync"),
        Effect::Held => json!("held"),
        Effect::Stands => json!("stands"),
        Effect::Report => json!("report"),
        Effect::Drift => json!("drift"),
        Effect::Settle => json!("settle"),
        Effect::Watch => json!("watch"),
        Effect::Stage => json!("stage"),
        Effect::Stood => json!("stood"),
        Effect::Rehold => json!("rehold"),
        Effect::Discard => json!("discard"),
        Effect::Refusing => json!("refusing"),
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
        let page = op
            .get(1)
            .and_then(Json::as_u64)
            .and_then(|page| usize::try_from(page).ok())
            .ok_or("an op naming no page")?;
        let event = event_of(op, plain).ok_or("an op the port cannot read")?;
        if states.len() <= page {
            states.resize(page + 1, State::Watched);
        }
        let (state, effects) = states[page].step(event);
        states[page] = state;
        let line = json!({
            "step": step,
            "page": page,
            "state": state_json(state),
            "effects": effects.iter().map(effect_json).collect::<Vec<_>>(),
        });
        println!("{line}");
    }
    Ok(())
}

pub fn run(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("usage: bench-driver pages <trace.json> [plain]");
        return ExitCode::FAILURE;
    };
    match replay(path, args.get(1).map(String::as_str) == Some("plain")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pages: {error}");
            ExitCode::FAILURE
        }
    }
}
