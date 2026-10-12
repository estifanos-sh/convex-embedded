//! A device over stdin and stdout, for the Node harness that talks to the deployment
//! (`packages/embedded/bench/proto`): one JSON command a line, one JSON answer a line. Byte
//! fields travel base64; every command but `open` names its field. `state` reports the process's
//! counted heap: the fields' resident memory.

use std::io::{BufRead, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use proto::{Device, Entry};
use serde_json::{json, Value as Json};

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

fn bytes(value: &Json) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(value.as_str().ok_or("not a string")?)
        .map_err(|error| error.to_string())
}

fn number(value: &Json) -> u32 {
    value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "it maps `Result` errors, which `map_err` hands over by value"
)]
fn failed(error: proto::Error) -> String {
    format!("{error:?}")
}

fn edit(device: &mut Device, field: &str, command: &Json) -> Result<Json, String> {
    let record = device
        .edit(
            field,
            number(&command["pos"]),
            number(&command["remove"]),
            command["text"].as_str().unwrap_or(""),
        )
        .map_err(failed)?;
    let image = command["image"]
        .as_bool()
        .unwrap_or(false)
        .then(|| device.text(field));
    let mut pending = device.pending(field).map_err(failed)?;
    pending.retain(|counter| *counter != record.counter);
    Ok(json!({
        "counter": record.counter,
        "base": record.base,
        "pending": pending,
        "record": STANDARD.encode(record.encode()),
        "len": device.len(field),
        "changes": record.changes.len(),
        "text": image,
    }))
}

fn answer(device: &mut Device, field: &str, command: &Json) -> Result<Json, String> {
    let mut entries = Vec::new();
    for entry in command["entries"].as_array().ok_or("no entries")? {
        entries.push(Entry::decode(&bytes(entry)?).map_err(|error| format!("{error:?}"))?);
    }
    let before = device.seq(field).map_err(failed)?;
    match device.answer(field, &entries) {
        Ok(own) => {
            // Every entry this answer applied, as `[writer, counter]`: when another device's
            // keystroke became visible here.
            let applied: Vec<Json> = entries
                .iter()
                .filter(|entry| entry.seq > before)
                .map(|entry| json!([STANDARD.encode(entry.writer.0), entry.counter]))
                .collect();
            Ok(json!({
                "ok": true,
                "seq": device.seq(field).map_err(failed)?,
                "own": own,
                "applied": applied,
            }))
        }
        Err(proto::Error::Gap { holds, answer }) => {
            Ok(json!({ "ok": false, "gap": true, "holds": holds, "answer": answer }))
        }
        Err(error) => Ok(json!({ "ok": false, "error": format!("{error:?}") })),
    }
}

fn preview(device: &mut Device, field: &str, command: &Json) -> Result<Json, String> {
    let mut entries = Vec::new();
    for entry in command["entries"].as_array().ok_or("no entries")? {
        entries.push(Entry::decode(&bytes(entry)?).map_err(|error| format!("{error:?}"))?);
    }
    match device.preview(field, &entries) {
        Ok(len) => Ok(json!({ "ok": true, "len": len })),
        Err(error) => Ok(json!({ "ok": false, "error": format!("{error:?}") })),
    }
}

fn stage(device: &mut Device, field: &str, command: &Json) -> Result<Json, String> {
    let mut pages = Vec::new();
    for page in command["pages"].as_array().ok_or("no pages")? {
        pages.push(bytes(page)?);
    }
    let root = match command.get("root") {
        Some(root) if !root.is_null() => {
            Some(<[u8; 32]>::try_from(bytes(root)?).map_err(|_| "a root is 32 bytes")?)
        }
        _ => None,
    };
    let held = device
        .stage(
            field,
            command["seq"].as_u64().unwrap_or(0),
            &pages,
            root,
            &command["held"]
                .as_array()
                .map_or_default(|held| held.iter().filter_map(Json::as_u64).collect::<Vec<_>>()),
        )
        .map_err(failed)?;
    Ok(json!({
        "ok": true,
        "seq": device.seq(field).map_err(failed)?,
        "len": device.len(field),
        "own": held.unwrap_or_default(),
    }))
}

fn handle(device: &mut Option<Device>, command: &Json) -> Result<Json, String> {
    let op = command["op"].as_str().unwrap_or("");
    if op == "open" {
        let opened = Device::open(
            command["dir"].as_str().unwrap_or("."),
            command["deployment"].as_str().unwrap_or(""),
            command["replica"].as_str().unwrap_or(""),
        )
        .map_err(|error| format!("{error:?}"))?;
        let writer = STANDARD.encode(opened.writer().0);
        *device = Some(opened);
        return Ok(json!({ "ok": true, "writer": writer }));
    }
    let device = device.as_mut().ok_or("not open")?;
    let field = command["field"].as_str().unwrap_or("");
    match op {
        "pending" => Ok(json!({ "ok": true, "pending": device.pending(field).map_err(failed)? })),
        "seq" => Ok(json!({
            "ok": true,
            "seq": device.seq(field).map_err(failed)?,
            "len": device.len(field),
        })),
        "edit" => edit(device, field, command),
        "answer" => answer(device, field, command),
        "stage" => stage(device, field, command),
        "preview" => preview(device, field, command),
        "settle" => {
            let reauthored = device
                .settle(
                    field,
                    command["counter"].as_u64().unwrap_or(0),
                    command["merged"].as_bool().unwrap_or(true),
                )
                .map_err(failed)?;
            Ok(json!({ "ok": true, "len": device.len(field), "reauthored": reauthored }))
        }
        "state" => {
            let usage = HEAP.process();
            let state = device.state(field).map_err(failed)?;
            Ok(json!({
                "text": state.text,
                "canonical": state.canonical,
                "seq": state.seq,
                "pending": state.pending,
                "divergences": state.divergences,
                "archive": state.archive,
                "root": STANDARD.encode(state.root),
                "live": usage.live,
                "peak": usage.peak,
            }))
        }
        _ => Err(format!("unknown op {op}")),
    }
}

fn main() {
    let mut device = None;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let answer = match serde_json::from_str::<Json>(&line) {
            Ok(command) => {
                handle(&mut device, &command).unwrap_or_else(|error| json!({ "error": error }))
            }
            Err(error) => json!({ "error": error.to_string() }),
        };
        if writeln!(stdout, "{answer}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            break;
        }
    }
}
