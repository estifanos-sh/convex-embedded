//! `queried <pack> <socket> [dir]`: the query-set frames (`ModifyQuerySet`) a device sends, over
//! the bench application's deployment in process (`heavy.rs`), for each rich-text keystroke into a
//! note it holds (`notes:whole`) online, and for one reconnect with [`QUEUED`] keystrokes queued.
//! A keystroke's follow is asked, asked again under the page's next capability once its push folds
//! (docs/spec/fields/feeds.yaml, Renewed), and let go when its answer agrees with its page; a
//! follow whose row has a push queued waits for that push's answer before it asks
//! (docs/spec/sync/driver.yaml, Follow), so a reconnect's frames do not grow with the queue
//! (principles.Cost). Gated with them: the reconnect's queue drains, and so does a row's that
//! follows its landed `body` and a `plain` the deployment wrote whole, whose queue holds a `plain`
//! write naming a character the device has not landed before `body` keystrokes: that write, and
//! every push behind it, waits on the follow the row then still asks (fields/log.yaml, Unlanded).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::{Driven, request};
use super::heavy::Socket;

const KEYSTROKES: u64 = 10;
const QUEUED: u64 = 19;
/// The query-set frames one keystroke may send: its row's follow asked, renewed and let go.
const KEYSTROKE: u64 = 3;
/// The query-set frames a reconnect may send: the session's query set, then its row's follow as one
/// keystroke's once the last queued push is answered.
const RECONNECT: u64 = 1 + KEYSTROKE;

fn keystroke(id: &str) -> Value {
    let mut object = Object::new();
    object.insert("id", Value::String(id.to_owned()));
    object.insert("pos", Value::Float64(0.0));
    object.insert("remove", Value::Float64(0.0));
    object.insert("text", Value::String("z".to_owned()));
    Value::Object(object)
}

fn plain(id: &str) -> Value {
    let mut object = Object::new();
    object.insert("id", Value::String(id.to_owned()));
    object.insert("pos", Value::Float64(1.0));
    object.insert("remove", Value::Float64(0.0));
    object.insert("text", Value::String("p".to_owned()));
    object.insert("plain", Value::Boolean(true));
    Value::Object(object)
}

/// Whether the last status the device reported since `heard` was emptied queues nothing.
fn drained(driven: &mut Driven) -> bool {
    let mut queued = None;
    for effect in driven.heard.take().into_iter().flatten() {
        if let CoreEffect::Status { status } = effect {
            queued = Some(status.queued);
        }
    }
    queued == Some(false)
}

/// The `ModifyQuerySet` frames the device sent since `heard` was last emptied.
pub(super) fn modified(socket: &mut Socket) -> u64 {
    let sent = socket
        .heard
        .replace(Vec::new())
        .into_iter()
        .flatten()
        .filter(|frame| frame.starts_with(r#"{"type":"ModifyQuerySet""#))
        .count();
    u64::try_from(sent).unwrap_or(u64::MAX)
}

/// The query-set frames `KEYSTROKES` online keystrokes into a held note sent, then those one
/// reconnect with `QUEUED` queued sent, and whether it drained the queue.
fn counted(pack: &str, program: &str, dir: &Path) -> Result<(u64, u64, bool), String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let ran = (|| -> Result<(u64, u64, bool), String> {
        let id = held(&mut driven, &mut socket)?;
        driven.call(CallKind::Mutation, "notes:edit", &keystroke(&id))?;
        socket.answer(&mut driven)?;
        socket.heard = Some(Vec::new());
        for _ in 0..KEYSTROKES {
            let call = driven.next_call();
            driven.drive(vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "notes:edit", &keystroke(&id)),
            }])?;
            socket.answer(&mut driven)?;
            if !matches!(driven.settled(call), Some(CoreAnswer::Returned { .. })) {
                return Err("an online keystroke did not settle".to_owned());
            }
        }
        let typed = modified(&mut socket);
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        for _ in 0..QUEUED {
            driven.call(CallKind::Mutation, "notes:edit", &keystroke(&id))?;
        }
        modified(&mut socket);
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        Ok((typed, modified(&mut socket), drained(&mut driven)))
    })();
    socket.close();
    std::fs::remove_dir_all(dir).ok();
    ran
}

/// Whether a reconnect drains a held note's queue of one `plain` write into the text the deployment
/// wrote whole, a log the device has not landed, then `QUEUED` keystrokes into its landed `body`,
/// whose follow an unanswered keystroke keeps standing across the offline.
fn mixed(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let ran = (|| -> Result<bool, String> {
        let id = held(&mut driven, &mut socket)?;
        driven.call(CallKind::Mutation, "notes:edit", &keystroke(&id))?;
        socket.answer(&mut driven)?;
        socket.write("notes:set", &serde_json::json!({ "id": id, "plain": "ab" }))?;
        socket.answer(&mut driven)?;
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "notes:edit", &keystroke(&id)),
        }])?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        driven.call(CallKind::Mutation, "notes:edit", &plain(&id))?;
        for _ in 0..QUEUED {
            driven.call(CallKind::Mutation, "notes:edit", &keystroke(&id))?;
        }
        driven.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        Ok(drained(&mut driven))
    })();
    socket.close();
    std::fs::remove_dir_all(dir).ok();
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale queried <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/queried"),
        std::path::PathBuf::from,
    );
    let ran = counted(pack, program, &dir)
        .and_then(|counted| Ok((counted, mixed(pack, program, &dir.with_extension("mixed"))?)));
    let ((typed, reconnect, emptied), mixed) = match ran {
        Ok(ran) => ran,
        Err(error) => {
            eprintln!("queried: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pass = typed <= KEYSTROKE * KEYSTROKES && reconnect <= RECONNECT && emptied && mixed;
    println!(
        "queried {}",
        serde_json::json!({
            "keystrokes": KEYSTROKES,
            "frames": typed,
            "queued": QUEUED,
            "frames a reconnect": reconnect,
            "drained": emptied,
            "mixed drained": mixed,
        })
    );
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a held row's online keystroke changes the query set three times, a reconnect with 19 queued four and drains them, as it does behind an unlanded field's write (sync/driver.yaml, Follow; fields/log.yaml, Unlanded; principles.Cost)",
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
