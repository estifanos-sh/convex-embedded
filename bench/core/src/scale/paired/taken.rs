//! `taken <notes pack> <socket> [dir]`: what a member who joins late is sent of a tag taken off a
//! page before he joined, over the notes demo's deployment in process as `paired.rs` plays it.
//! Alice makes a space and a page in it and puts two tags on it (`pages:tag`), then takes one off;
//! Bob joins the space by link after that, opens the page (`pages:get`), which returns the tag left
//! standing, and puts on a tag of his own, for which his device follows the field. Plain Convex
//! sends him what the query returns and nothing else (docs/spec/principles.yaml, Convex,
//! Authorization). Counted: the answers of the deployment to his device that hold the taken tag's
//! name, in their text or in the bytes they carry, in a shared space and in a private one, whose
//! tags the demo keeps plain, and where a plain Convex client of Alice's takes the tag off. In the
//! control that client writes every tag, so none carries a room frame
//! (docs/spec/fields/conflicts.yaml, Framed).

use std::path::Path;
use std::process::ExitCode;

use bench_driver::scale::driver::unbase64;
use binding::{CallKind, CoreInput};
use value::Value;

use super::founded::{joined, shared};
use super::spaced::within;
use super::{Socket, World, object, request, token};
use crate::scale::scratch;

/// Bob's session, as [`shared`] boots him.
const BOB: u32 = 2;
const PAGE: u32 = 9_401;
const KEPT: &str = "standing";
const TAKEN: &str = "whistleblower";
/// The tag Bob adds once he has the page open.
const OWN: &str = "arrived";

/// Who writes a tag.
#[derive(Clone, Copy)]
enum By {
    /// Alice's device, in a room frame.
    Device,
    /// A plain Convex client of hers, in none.
    Client,
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// Whether `value` holds `name` in a string, or in the bytes it carries.
fn holds(value: &serde_json::Value, name: &str) -> bool {
    match value {
        serde_json::Value::String(text) => text.contains(name),
        serde_json::Value::Array(items) => items.iter().any(|item| holds(item, name)),
        serde_json::Value::Object(fields) => match fields.get("$bytes") {
            Some(serde_json::Value::String(bytes)) => unbase64(bytes)
                .windows(name.len())
                .any(|part| part == name.as_bytes()),
            _ => fields.values().any(|field| holds(field, name)),
        },
        _ => false,
    }
}

/// The deployment's answers to Bob's device that hold the tag taken off before he joined a space of
/// `kind`.
fn told(
    notes: &str,
    program: &str,
    dir: &Path,
    kind: &str,
    [on, off]: [By; 2],
) -> Result<u64, String> {
    let mut world = World::on(Socket::serving(program, "notes", 0)?);
    let (_, space) = shared(&mut world, notes, dir, kind)?;
    world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", text("")),
        ]),
    )?;
    world.settle()?;
    let page = within(&mut world.socket, "pages", "space", &space)?;
    world.socket.heard = Some(Vec::new());
    world.socket.hearing = Some(BOB);
    for (tag, present, by) in [(KEPT, true, on), (TAKEN, true, on), (TAKEN, false, off)] {
        match by {
            By::Device => {
                let args = object(&[
                    ("id", page.clone()),
                    ("tag", text(tag)),
                    ("present", Value::Boolean(present)),
                ]);
                world.call(0, CallKind::Mutation, "pages:tag", &args)?;
            }
            By::Client => {
                let frame = serde_json::json!({
                    "type": "Mutation",
                    "requestId": 0,
                    "udfPath": "pages:tag",
                    "args": [{ "id": page.as_str(), "tag": tag, "present": present }],
                });
                let answers = (world.socket).read_as(Some(&token("alice")), &frame.to_string())?;
                if !answers
                    .iter()
                    .any(|answer| answer.contains(r#""success":true"#))
                {
                    return Err(format!("pages:tag answered {answers:?}"));
                }
            }
        }
        world.settle()?;
    }
    joined(&mut world, &space, &mut |world, trust| {
        world.call(0, CallKind::Mutation, "_embedded/keys:unlock", &trust)?;
        Ok(())
    })?;
    let bob = world.peers.get_mut(1).ok_or("no bob")?;
    let provider = bob.provider;
    let args = object(&[("id", page.clone())]);
    bob.driven.drive(vec![CoreInput::Watch {
        watch: PAGE,
        provider,
        request: request(CallKind::Query, "pages:get", &args),
        hosted: true,
    }])?;
    world.settle()?;
    let shown = world.call(1, CallKind::Query, "pages:get", &args)?;
    let tags = shown.get("meta").and_then(|meta| meta.get("tags")).cloned();
    if tags != Some(Value::Array(vec![text(KEPT)])) {
        return Err(format!(
            "{kind}: bob is shown the tags {tags:?}, not {KEPT} alone"
        ));
    }
    let tag = object(&[
        ("id", page),
        ("tag", text(OWN)),
        ("present", Value::Boolean(true)),
    ]);
    world.call(1, CallKind::Mutation, "pages:tag", &tag)?;
    world.settle()?;
    let answers: Vec<serde_json::Value> = (world.socket.heard.take().into_iter().flatten())
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter(|frame| frame["type"] == "Transition")
        .flat_map(|frame| {
            frame["modifications"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    world.socket.close();
    if !answers.iter().any(|answer| holds(answer, KEPT)) {
        return Err(format!("{kind}: no answer to bob's device holds {KEPT}"));
    }
    let told = answers.iter().filter(|answer| holds(answer, TAKEN));
    u64::try_from(told.count()).map_err(|error| error.to_string())
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(notes), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale taken <notes pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = scratch(args.get(2), "taken");
    let mut passed = true;
    for (gate, name, kind, by) in [
        (
            "answers sent a member who joined a shared space after a tag was taken off its page that hold the tag's name",
            "shared",
            "shared",
            [By::Device; 2],
        ),
        (
            "answers sent a member who joined a private space after a tag was taken off its page that hold the tag's name",
            "private",
            "private",
            [By::Device; 2],
        ),
        (
            "the same of a shared space where a plain Convex client took off the tag her device put on",
            "mixed",
            "shared",
            [By::Device, By::Client],
        ),
        (
            "the same of a shared space where a plain Convex client put the tag on and took it off",
            "plain",
            "shared",
            [By::Client; 2],
        ),
    ] {
        let at = dir.join(name);
        let ran = std::fs::create_dir_all(&at)
            .map_err(|error| format!("{}: {error}", at.display()))
            .and_then(|()| told(notes, program, &at, kind, by));
        match ran {
            Ok(count) => passed &= bench_trace::exact("", gate, "answers", count, 0),
            Err(error) => {
                eprintln!("taken: {name}: {error}");
                passed = false;
            }
        }
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
