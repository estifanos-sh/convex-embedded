//! `bench-driver scale edge`: one update across the sync edge, at a small and a large answer
//! (B4). A hosted watch's update is read from its frame's text and taken up as the bytes a watch
//! is published with; a held page's update is read and taken up as the page the driver lands.
//! Each line counts the edge's crossings ([`remote::sync::CROSSINGS`]: frame bytes in, copies
//! of the value and their bytes, transcodes) and the allocations and bytes allocated.

use std::process::ExitCode;
use std::sync::Arc;

use remote::page::Span;
use remote::sync::{CROSSINGS, Crossed, ServerMessage, SyncClient, UdfPath};
use value::Object;

use super::driver::{base64, timestamp};
use crate::HEAP;

/// A body of about 200 B, two of its escapes JSON's, so 5 rows are a ~1.8 KB answer and 3,400 a ~1.1 MB one.
const BODY: &str = r#"the quick brown fox jumps over the lazy dog, and then the lazy dog \"wakes\" up\nto chase it across the field, past the barn, the pond and the old oak tree on the hill"#;

fn document(at: usize) -> String {
    format!(
        r#"{{"_id":"k{at:031}","_creationTime":{at},"title":"note {at}","body":"{BODY}","tags":["a","b"],"done":false,"rank":{{"$integer":"AQAAAAAAAAA="}}}}"#
    )
}

fn frame(query: u32, value: &str) -> String {
    format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":0,"identity":0,"ts":"{from}"}},"endVersion":{{"querySet":1,"identity":0,"ts":"{to}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}]}}"#,
        from = timestamp(0),
        to = timestamp(1)
    )
}

fn line(what: &str, n: usize, crossed: Crossed, blocks: u64, allocated: u64) {
    println!(
        "edge: {what} at {n} rows: {} bytes in, {} copies, {} bytes copied, {} transcodes, {blocks} allocations, {allocated} bytes allocated",
        crossed.inbound, crossed.copies, crossed.copied, crossed.transcodes
    );
}

fn hosted(n: usize) -> Result<(), String> {
    let mut client = SyncClient::new();
    let path: UdfPath = "notes:list".parse().map_err(|_| "a function path")?;
    let subscriber = client.subscribe(path, Object::new());
    let rows = (0..n).map(document).collect::<Vec<_>>().join(",");
    let text = frame(subscriber.query(), &format!("[{rows}]"));
    CROSSINGS.take();
    let (usage, published) = HEAP.measure(|| -> Result<usize, String> {
        let message = ServerMessage::decode(&text).map_err(|error| error.to_string())?;
        client.receive_message(message)?;
        let result = client
            .latest_results()
            .shared(&subscriber)
            .ok_or("the update holds no result")?;
        result
            .encoded()
            .map(|bytes| bytes.len())
            .ok_or_else(|| "the update holds no value".to_owned())
    });
    let crossed = CROSSINGS.take();
    published?;
    line(
        "a hosted watch's update",
        n,
        crossed,
        usage.blocks,
        usage.allocated,
    );
    Ok(())
}

fn held(n: usize) -> Result<(), String> {
    let mut client = SyncClient::new();
    let path: UdfPath = "embedded:pull".parse().map_err(|_| "a function path")?;
    let subscriber = client.subscribe(path, Object::new());
    let held = (0..n)
        .map(|at| storage::RemotePrint {
            print: u64::try_from(at).unwrap_or(u64::MAX).to_be_bytes(),
            table: Arc::from("notes"),
            id: Arc::from(format!("r{at}")),
        })
        .collect::<Arc<[_]>>();
    let prints = held.iter().flat_map(|row| row.print).collect::<Vec<u8>>();
    let changes = (0..n)
        .map(|at| {
            format!(
                r#"{{"table":"notes","rowId":"r{at}","fields":{{"_creationTime":{at},"title":"note {at}","body":"{BODY}","tags":["a","b"],"done":false}}}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let value = format!(
        r#"{{"fingerprints":{{"$bytes":"{}"}},"changes":[[{changes}]],"files":[]}}"#,
        base64(&prints)
    );
    let text = frame(subscriber.query(), &value);
    CROSSINGS.take();
    let (usage, taken) = HEAP.measure(|| -> Result<(), String> {
        let message = ServerMessage::decode(&text).map_err(|error| error.to_string())?;
        client.receive_message(message)?;
        match client.lift(subscriber) {
            Some(remote::sync::FunctionResult::Value(value)) => {
                Span::fetched(value.shared(), "page", (&held, None))
                    .map(drop)
                    .map_err(|error| error.to_string())
            }
            _ => Err("the update holds no value".to_owned()),
        }
    });
    let crossed = CROSSINGS.take();
    taken?;
    line(
        "a held page's update",
        n,
        crossed,
        usage.blocks,
        usage.allocated,
    );
    Ok(())
}

/// Values whose encoding read straight from their text must be the one their tree encodes:
/// fields out of name order, escaped names and strings, tagged scalars, a tag beside another
/// field, a device-minted id, empty containers and nesting.
const SPELLED: &[&str] = &[
    "null",
    "[true,false,0,-1.5,1e300,12345678901234567890]",
    r#"{"b":1,"a":{"d":[],"c":{}},"\u0061b":"x\"y\n\u00e9"}"#,
    r#"{"$integer":"AQAAAAAAAAA="}"#,
    r#"[{"$float":"AAAAAAAA+H8="},{"$bytes":"AAEC"},{"$bytes":""}]"#,
    r#"{"$integer":"AQAAAAAAAAA=","z":null}"#,
    r#"{"$integer":7,"$bytes":[1]}"#,
    r#"{"id":"notes|00112233445566778899aabbccddeeff","é":"ü","":""}"#,
    r#"[[[{"k":[{"z":1,"y":2,"x":3}]}]],"tail"]"#,
];

fn parity() -> Result<(), String> {
    for text in SPELLED {
        let read =
            remote::sync::Returned::read(text).map_err(|error| format!("{text}: {error}"))?;
        let tree = storage::json::value(text).map_err(|error| format!("{text}: {error}"))?;
        if read.bytes() != tree.encode().as_slice() {
            return Err(format!(
                "{text} is read into another encoding than its tree's"
            ));
        }
    }
    let refused = [
        r#"{"a":1,"a":2}"#,
        r#"{"$commitTs":null}"#,
        r#"{"$integer":"AQ=="}"#,
    ];
    if let Some(text) = refused
        .into_iter()
        .find(|text| remote::sync::Returned::read(text).is_ok())
    {
        return Err(format!("{text} is read, not refused"));
    }
    println!(
        "edge: {} values read into their trees' encodings",
        SPELLED.len()
    );
    Ok(())
}

pub fn run() -> ExitCode {
    let ran = parity().and_then(|()| {
        [5, 3_400]
            .into_iter()
            .try_for_each(|n| hosted(n).and_then(|()| held(n)))
    });
    match ran {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            println!("edge: {error}");
            ExitCode::FAILURE
        }
    }
}
