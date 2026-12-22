//! `queried <pack> <socket> [dir]`: the query-set frames (`ModifyQuerySet`) a device sends, over
//! the bench application's deployment in process (`heavy.rs`), for each rich-text keystroke into a
//! note it holds (`notes:whole`) online, and for one reconnect with [`QUEUED`] keystrokes queued.
//! A keystroke's follow is asked, asked again under the page's next capability once its push folds
//! (docs/spec/fields/feeds.yaml, Renewed), and let go when its answer agrees with its page; a
//! follow whose row has a push queued waits for that push's answer before it asks
//! (docs/spec/sync/driver.yaml, Follow), so a reconnect's frames do not grow with the queue
//! (principles.Cost).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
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
/// reconnect with `QUEUED` queued sent.
fn counted(pack: &str, program: &str, dir: &Path) -> Result<(u64, u64), String> {
    let mut socket = Socket::open(program)?;
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let ran = (|| -> Result<(u64, u64), String> {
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
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        Ok((typed, modified(&mut socket)))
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
    let (typed, reconnect) = match counted(pack, program, &dir) {
        Ok(counted) => counted,
        Err(error) => {
            eprintln!("queried: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pass = typed <= KEYSTROKE * KEYSTROKES && reconnect <= RECONNECT;
    println!(
        "queried {}",
        serde_json::json!({
            "keystrokes": KEYSTROKES,
            "frames": typed,
            "queued": QUEUED,
            "frames a reconnect": reconnect,
        })
    );
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "a held row's online keystroke changes the query set three times, a reconnect with 19 queued four (sync/driver.yaml, Follow; principles.Cost)",
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
