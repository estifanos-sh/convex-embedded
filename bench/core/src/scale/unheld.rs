//! `unheld <notes pack> <deployment socket> <dir>`: a signed-in device splits a block and moves the
//! new one, is answered the split's push alone, and reads the page's blocks
//! (docs/spec/sync/pages.yaml, Rejected). One `gate` line a case, red where a watch is handed a
//! failure.

use binding::{CallKind, CoreInput};
use std::cell::Cell;
use std::path::Path;
use std::process::ExitCode;
use value::Value;

use super::cleared::settle;
use super::created::{World, object, paginated};
use super::device::request;

#[derive(Clone, Copy)]
enum Case {
    Read,
    Delivered,
    Closed,
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

#[expect(clippy::too_many_lines, reason = "one history, its acts in order")]
fn case(pack: &str, (program, dir): (&str, &Path), case: Case) -> Result<String, String> {
    let mut world = World::open(pack, program, dir)?;
    let space = world.call(
        "spaces:create",
        &object([("kind", text("shared")), ("name", text("made"))]),
    )?;
    settle(&mut world.driven, &mut world.socket)?;
    let page = world.call(
        "pages:create",
        &object([
            ("space", text(&space)),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", text("")),
        ]),
    )?;
    settle(&mut world.driven, &mut world.socket)?;
    for (key, after) in [("first", Value::Null), ("second", text("first"))] {
        world.call(
            "blocks:insert",
            &object([
                ("space", text(&space)),
                ("page", text(&page)),
                ("parent", Value::Null),
                ("after", after),
                ("key", text(key)),
                ("type", text("paragraph")),
                ("props", object([])),
                ("text", text("")),
            ]),
        )?;
    }
    settle(&mut world.driven, &mut world.socket)?;
    let blocks = (
        "pages:blocks",
        object([
            ("id", text(&page)),
            ("parent", Value::Null),
            ("paginationOpts", paginated()),
        ]),
    );
    // Of another `numItems`: a watch of the same request is handed the first watch's answer, not a
    // run of its own over the store.
    let asked = (
        "pages:blocks",
        object([
            ("id", text(&page)),
            ("parent", Value::Null),
            (
                "paginationOpts",
                object([("numItems", Value::Float64(11.0)), ("cursor", Value::Null)]),
            ),
        ]),
    );
    let watched = [blocks, asked];
    world.watch(&watched[..1])?;
    // The page view's other reads: a run over a row no held query returns answers the
    // deployment's copy alone (docs/spec/queries/watches.yaml, `Upgraded`).
    for (watch, name, args) in [
        (3, "pages:get", object([("id", text(&page))])),
        (
            4,
            "members:list",
            object([("space", text(&space)), ("paginationOpts", paginated())]),
        ),
    ] {
        world.driven.drive(vec![CoreInput::Watch {
            watch,
            provider: world.provider,
            request: request(CallKind::Query, name, &args),
            hosted: true,
        }])?;
    }
    settle(&mut world.driven, &mut world.socket)?;
    world.call(
        "blocks:split",
        &object([
            ("space", text(&space)),
            ("block", text("second")),
            ("at", Value::Float64(0.0)),
            ("key", text("split")),
            ("type", text("paragraph")),
            ("props", object([])),
            ("base", text("")),
        ]),
    )?;
    world.call(
        "blocks:move",
        &object([
            ("block", text("split")),
            ("parent", Value::Null),
            ("after", Value::Null),
        ]),
    )?;
    let pushed = Cell::new(false);
    world.socket.stalled.insert(0);
    world.socket.answering(&mut world.driven, &|frame| {
        frame["type"] == "ModifyQuerySet" || frame["type"] == "Mutation" && pushed.replace(true)
    })?;
    if matches!(case, Case::Closed) {
        world.driven.drive(vec![CoreInput::Unwatch { watch: 1 }])?;
    }
    if !matches!(case, Case::Read) {
        // What the socket never carried goes again on the next connection.
        for online in [false, true] {
            world.driven.drive(vec![CoreInput::Network { online }])?;
        }
        for _ in 0..2 {
            settle(&mut world.driven, &mut world.socket)?;
            world.socket.moved(&mut world.driven)?;
        }
    }
    if !matches!(case, Case::Delivered) {
        let (name, args) = &watched[1];
        world.driven.drive(vec![CoreInput::Watch {
            watch: 2,
            provider: world.provider,
            request: request(CallKind::Query, name, args),
            hosted: false,
        }])?;
    }
    Ok(world.shown(&watched, 0))
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let [pack, program, dir] = args else {
        eprintln!("usage: bench-core scale unheld <notes pack> <deployment socket> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let mut held = true;
    for (at, (gate, ran)) in [
        ("the store answers", Case::Read),
        ("the watch keeps its rows", Case::Delivered),
        ("its page closed", Case::Closed),
    ]
    .into_iter()
    .enumerate()
    {
        let found = case(pack, (program, &dir.join(at.to_string())), ran);
        let pass = found.as_ref().is_ok_and(|shown| !shown.contains("FAILURE"));
        held &= pass;
        println!(
            "gate {}",
            serde_json::json!({ "gate": format!("unheld: {gate}"), "pass": pass, "found": format!("{found:?}") })
        );
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
