//! A device over stdin and stdout, for the Node harness that talks to the deployment
//! (`packages/embedded/bench/proto`): one JSON command a line, one JSON answer a line. Byte
//! fields travel base64. `state` reports the process's counted heap: the field's resident memory.

use std::io::{BufRead, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use proto::{Device, Entry, Runs};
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

fn handle(device: &mut Option<Device>, command: &Json) -> Result<Json, String> {
    let op = command["op"].as_str().unwrap_or("");
    if op == "open" {
        *device = Some(
            Device::open(
                command["dir"].as_str().unwrap_or("."),
                command["deployment"].as_str().unwrap_or(""),
                command["replica"].as_str().unwrap_or(""),
            )
            .map_err(|error| format!("{error:?}"))?,
        );
        let writer = device
            .as_ref()
            .map_or_else(Vec::new, |device| device.writer().0.to_vec());
        return Ok(
            json!({ "ok": true, "writer": STANDARD.encode(writer), "seq": device.as_ref().map_or(0, Device::seq) }),
        );
    }
    let device = device.as_mut().ok_or("not open")?;
    match op {
        "edit" => {
            let record = device
                .edit(
                    number(&command["pos"]),
                    number(&command["remove"]),
                    command["text"].as_str().unwrap_or(""),
                )
                .map_err(|error| format!("{error:?}"))?;
            Ok(json!({
                "counter": record.counter,
                "base": record.base,
                "record": STANDARD.encode(record.encode()),
                "len": device.text().chars().count(),
            }))
        }
        "answer" => {
            let mut entries = Vec::new();
            for entry in command["entries"].as_array().ok_or("no entries")? {
                entries.push(Entry::decode(&bytes(entry)?).map_err(|error| format!("{error:?}"))?);
            }
            match device.answer(&entries) {
                Ok(()) => Ok(json!({ "ok": true, "seq": device.seq() })),
                Err(proto::Error::Gap { holds, answer }) => {
                    Ok(json!({ "ok": false, "gap": true, "holds": holds, "answer": answer }))
                }
                Err(error) => Ok(json!({ "ok": false, "error": format!("{error:?}") })),
            }
        }
        "snapshot" => {
            let runs =
                Runs::decode(&bytes(&command["runs"])?).map_err(|error| format!("{error:?}"))?;
            let root: [u8; 32] = bytes(&command["root"])?
                .try_into()
                .map_err(|_| "a root is 32 bytes")?;
            device
                .snapshot(command["seq"].as_u64().unwrap_or(0), runs, root)
                .map_err(|error| format!("{error:?}"))?;
            Ok(json!({ "ok": true, "seq": device.seq() }))
        }
        "settle" => {
            device
                .settle(
                    command["counter"].as_u64().unwrap_or(0),
                    command["merged"].as_bool().unwrap_or(true),
                )
                .map_err(|error| format!("{error:?}"))?;
            Ok(json!({ "ok": true }))
        }
        "state" => {
            let usage = HEAP.process();
            let root = device.root().map_err(|error| format!("{error:?}"))?;
            Ok(json!({
                "text": device.text(),
                "canonical": device.canonical_text().map_err(|error| format!("{error:?}"))?,
                "seq": device.seq(),
                "pending": device.pending(),
                "divergences": device.divergences(),
                "root": STANDARD.encode(root),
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
