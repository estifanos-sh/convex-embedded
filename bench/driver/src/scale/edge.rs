//! `bench-driver scale edge`: one update across the sync edge, at a small and a large answer
//! (B4). A hosted watch's update is read from its frame's text and taken up as the bytes a watch
//! is published with; a held page's update is read and taken up as the page the driver lands.
//! Each line counts the edge's crossings ([`remote::sync::CROSSINGS`]: frame bytes in, copies
//! of the value and their bytes, transcodes) and the allocations and bytes allocated.

use std::collections::BTreeMap;
use std::process::ExitCode;

use remote::page::PageAnswer;
use remote::sync::{
    CROSSINGS, Crossed, FunctionResult, Returned, ServerMessage, SubscriberId, SyncClient, UdfPath,
};
use value::{Object, Value};

use super::driver::{chunked, timestamp};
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
    let path: UdfPath = "_embedded/read/notes:list"
        .parse()
        .map_err(|_| "a function path")?;
    let subscriber = client.subscribe(path, Object::new());
    let changes = (0..n)
        .map(|at| {
            format!(
                r#"{{"table":"notes","rowId":"r{at}","fields":{{"_creationTime":{at},"title":"note {at}","body":"{BODY}","tags":["a","b"],"done":false}}}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let result = vec!["null"; n].join(",");
    let rows = (0..n)
        .map(|at| format!(r#"{{"path":"/page/{at}","table":"notes","rowId":"r{at}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let value = format!(
        r#"{{"changes":[[{changes}]],"files":[],"result":{{"page":[{result}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}],"resultHash":"h"}}"#
    );
    let text = frame(subscriber.query(), &chunked(&value));
    CROSSINGS.take();
    let (usage, taken) = HEAP.measure(|| -> Result<(), String> {
        let message = ServerMessage::decode(&text).map_err(|error| error.to_string())?;
        client.receive_message(message)?;
        match client.lift(subscriber) {
            Some(FunctionResult::Value(value)) => {
                PageAnswer::decode(value.shared(), "page".to_owned(), Value::Null)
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
        let read = Returned::read(text).map_err(|error| format!("{text}: {error}"))?;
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
        .find(|text| Returned::read(text).is_ok())
    {
        return Err(format!("{text} is read, not refused"));
    }
    println!(
        "edge: {} values read into their trees' encodings",
        SPELLED.len()
    );
    Ok(())
}

/// A deployment answering one read's chunk queries as Convex runs them: a query runs at the
/// snapshot of the transition that first answers it and again only when the data changes, and
/// its text names that snapshot as a read's caps do (docs/spec/sync/pages.yaml, Chunked).
struct Deployment {
    client: SyncClient,
    subscriber: SubscriberId,
    /// The queries the client holds, by id, with the chunk index each asks.
    queries: BTreeMap<u64, usize>,
    fresh: Vec<u64>,
    /// The client's newest query set version.
    set: u64,
    /// The last transition's end: its query set version and snapshot.
    last: (u64, u64),
    /// The width of the text's rows.
    rows: usize,
    /// Whether a set's chunks each name another digest.
    disagree: bool,
    /// The chunk indexes whose runs fail, the open's aside.
    failing: Vec<usize>,
    /// The chunk index the device cannot read.
    malformed: Option<usize>,
    /// The snapshot whose text's digest every chunk names, in place of its own.
    digest_of: Option<u64>,
    /// The chunk count a chunk index names in place of the text's.
    counts: BTreeMap<usize, usize>,
    /// The last result sent for each query, which Convex sends again only once it changes.
    sent: BTreeMap<u64, String>,
    /// The seed and clock each query asked, and those the open's runs minted, each with the digest
    /// of the text its run answered.
    drawn: BTreeMap<u64, serde_json::Value>,
    minted: Vec<(serde_json::Value, String)>,
    /// Whether a set's chunk asked with a pair its text's digest is not minted for is refused, as
    /// the deployment's seal over the digest refuses it.
    sealed: bool,
    /// Whether a set's chunks answer no seed and clock.
    undrawn: bool,
}

impl Deployment {
    fn open() -> Result<Self, String> {
        let mut client = SyncClient::new();
        let path: UdfPath = "_embedded/read/notes:list"
            .parse()
            .map_err(|_| "a function path")?;
        let mut args = Object::new();
        args.insert("embeddedRead".to_owned(), Value::Object(Object::new()));
        let subscriber = client.subscribe(path, args);
        let mut deployment = Self {
            client,
            subscriber,
            queries: BTreeMap::new(),
            fresh: Vec::new(),
            set: 0,
            last: (0, 0),
            rows: 64,
            disagree: false,
            failing: Vec::new(),
            malformed: None,
            digest_of: None,
            counts: BTreeMap::new(),
            sent: BTreeMap::new(),
            drawn: BTreeMap::new(),
            minted: Vec::new(),
            undrawn: false,
            sealed: false,
        };
        deployment.drain()?;
        Ok(deployment)
    }

    fn drain(&mut self) -> Result<(), String> {
        while let Some(message) = self.client.pop_next_message() {
            let message: serde_json::Value =
                serde_json::from_str(&message.encode()).map_err(|error| error.to_string())?;
            if let Some(version) = message["newVersion"].as_u64() {
                self.set = version;
            }
            for modification in message["modifications"].as_array().into_iter().flatten() {
                let Some(query) = modification["queryId"].as_u64() else {
                    continue;
                };
                if modification["type"] == "Add" {
                    let chunk = &modification["args"][0]["embeddedRead"]["chunk"];
                    let at = match chunk.as_u64() {
                        Some(at) => usize::try_from(at).map_err(|error| error.to_string())?,
                        None if chunk.is_null() => 0,
                        None => return Err(format!("a chunk index spelled {chunk}")),
                    };
                    let drawn = &modification["args"][0]["embeddedRead"]["drawn"];
                    if !chunk.is_null() && !self.minted.iter().any(|(minted, _)| minted == drawn) {
                        return Err(format!(
                            "chunk {at} asked the seed and clock {drawn}, which no open of the read minted"
                        ));
                    }
                    self.drawn.insert(query, drawn.clone());
                    self.queries.insert(query, at);
                    self.fresh.push(query);
                } else {
                    self.queries.remove(&query);
                    self.drawn.remove(&query);
                    self.sent.remove(&query);
                    self.fresh.retain(|fresh| *fresh != query);
                }
            }
        }
        Ok(())
    }

    /// The text at `snapshot` in `count` chunks, at transition `ts`: every query the client holds
    /// rerun when the data `changed`, else only the queries not yet run, in descending index order
    /// when `reversed`; a rerun query is sent only when its result changed, as Convex's
    /// `SyncState::complete_fetch` sends it. Once the data `changed`, the queries the client then
    /// asks are answered at the same snapshot, as Convex answers every query it is newly asked.
    fn transition(
        &mut self,
        ts: u64,
        snapshot: u64,
        count: usize,
        changed: bool,
        reversed: bool,
    ) -> Result<(), String> {
        let mut run: Vec<(u64, usize)> = if changed {
            self.queries
                .iter()
                .map(|(query, at)| (*query, *at))
                .collect()
        } else {
            self.fresh
                .iter()
                .filter_map(|query| self.queries.get(query).map(|at| (*query, *at)))
                .collect()
        };
        run.sort_by_key(|(_, at)| *at);
        if reversed {
            run.reverse();
        }
        self.fresh.clear();
        let mut modifications = Vec::new();
        for (query, at) in run {
            let mut failing =
                self.failing.contains(&at) && query != u64::from(self.subscriber.query());
            let value = if failing {
                r#""errorMessage":"failed""#.to_owned()
            } else if self.malformed == Some(at) {
                format!(r#""value":{{"text":"","chunk":{at}}}"#)
            } else {
                let (value, stale) = self.chunk(query, at, ts, snapshot, count);
                failing = stale;
                value
            };
            if self.sent.get(&query) == Some(&value) {
                continue;
            }
            let kind = if failing {
                "QueryFailed"
            } else {
                "QueryUpdated"
            };
            modifications.push(format!(
                r#"{{"type":"{kind}","queryId":{query},{value},"logLines":[]}}"#
            ));
            self.sent.insert(query, value);
        }
        let modifications = modifications.join(",");
        let frame = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{from_set},"identity":0,"ts":"{from}"}},"endVersion":{{"querySet":{to_set},"identity":0,"ts":"{to}"}},"modifications":[{modifications}]}}"#,
            from_set = self.last.0,
            from = timestamp(self.last.1),
            to_set = self.set,
            to = timestamp(ts),
        );
        let message = ServerMessage::decode(&frame).map_err(|error| error.to_string())?;
        self.client.receive_message(message)?;
        self.last = (self.set, ts);
        self.drain()?;
        if changed && !self.fresh.is_empty() {
            return self.transition(ts, snapshot, count, false, reversed);
        }
        Ok(())
    }

    /// Chunk `at`'s answer to `query` at transition `ts`, and whether the deployment refused it for
    /// a seed and clock not minted for its text.
    fn chunk(
        &mut self,
        query: u64,
        at: usize,
        ts: u64,
        snapshot: u64,
        count: usize,
    ) -> (String, bool) {
        let asked = self
            .drawn
            .get(&query)
            .filter(|drawn| !drawn.is_null())
            .cloned();
        let clock = asked
            .as_ref()
            .and_then(|drawn| drawn["clock"].as_u64())
            .unwrap_or(ts);
        let text = self.text(snapshot, clock);
        let named = self.text(self.digest_of.unwrap_or(snapshot), clock);
        let digest = value::Hex::encode(&value::Domain::CHUNK.hash(named.as_bytes()));
        let piece = text.len().div_ceil(count);
        let from = (at * piece).min(text.len());
        let stale = asked.as_ref().is_some_and(|asked| {
            self.sealed
                && !self
                    .minted
                    .iter()
                    .any(|(minted, sealed)| minted == asked && *sealed == digest)
        });
        let digest = if self.disagree {
            format!("{at:0>64}")
        } else {
            digest
        };
        let drawn = asked.unwrap_or_else(|| {
            let minted = serde_json::json!({ "seed": format!("{ts:032x}"), "clock": ts, "upTo": ts.to_string(), "caller": false, "mac": format!("{:032x}", ts + 1) });
            self.minted.push((minted.clone(), digest.clone()));
            minted
        });
        let mut chunk = serde_json::json!({
            "text": &text[from..((at + 1) * piece).min(text.len())],
            "chunk": at,
            "chunks": self.counts.get(&at).copied().unwrap_or(count),
            "digest": digest,
            "drawn": drawn,
        });
        if self.undrawn
            && let Some(chunk) = chunk.as_object_mut()
        {
            chunk.remove("drawn");
        }
        if stale {
            (
                r#""errorMessage":"A read's seed or clock is not its open's.""#.to_owned(),
                true,
            )
        } else {
            (format!(r#""value":{chunk}"#), false)
        }
    }

    /// The text at `snapshot` of a run reading the clock `clock`.
    fn text(&self, snapshot: u64, clock: u64) -> String {
        format!(
            r#"{{"snapshot":{snapshot},"clock":{clock},"rows":"{}"}}"#,
            "r".repeat(self.rows)
        )
    }

    /// Whether the read's answer is refused `EMBEDDED_INVARIANT`.
    fn invariant(&mut self) -> bool {
        matches!(
            self.client.lift(self.subscriber),
            Some(FunctionResult::ConvexError(error))
                if error.data.get("code").and_then(|code| code.as_str()) == Some("EMBEDDED_INVARIANT")
        )
    }

    /// Whether the read's answer is the whole text at `snapshot`, read at the clock of the open's
    /// newest evaluation.
    fn landed(&mut self, snapshot: u64) -> Result<bool, String> {
        let clock = self
            .minted
            .last()
            .and_then(|(minted, _)| minted["clock"].as_u64())
            .unwrap_or(0);
        self.shows(snapshot, clock)
    }

    /// Whether the read's answer is the whole text at `snapshot` read at `clock`.
    fn shows(&mut self, snapshot: u64, clock: u64) -> Result<bool, String> {
        let expected =
            Returned::read(&self.text(snapshot, clock)).map_err(|error| error.to_string())?;
        Ok(matches!(
            self.client.lift(self.subscriber),
            Some(FunctionResult::Value(value)) if value.bytes() == expected.bytes()
        ))
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a set's later chunks, run at a later snapshot, land.
fn grown() -> Result<(), String> {
    let mut grown = Deployment::open()?;
    grown.transition(1, 1, 2, false, false)?;
    grown.transition(2, 2, 2, false, false)?;
    if grown.landed(2)? {
        Ok(())
    } else {
        Err("a read's later chunks, run at a later snapshot, never land".to_owned())
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a shrink is taken whatever order its chunks arrive in.
fn shrunk() -> Result<(), String> {
    let mut shrunk = Deployment::open()?;
    shrunk.transition(1, 1, 2, false, false)?;
    shrunk.transition(2, 2, 2, true, false)?;
    shrunk.transition(3, 3, 1, true, true)?;
    let landed = shrunk.landed(3)?;
    if landed && shrunk.queries.len() == 1 {
        Ok(())
    } else {
        Err(format!(
            "a read shrunk to one chunk, its index 1 first, {}lands and holds {} queries",
            if landed { "" } else { "never " },
            shrunk.queries.len()
        ))
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a count past Convex's limits refuses the read.
fn past() -> Result<(), String> {
    let mut past = Deployment::open()?;
    past.transition(1, 1, 1_000, false, false)
        .map_err(|error| format!("a read naming 1,000 chunks restarts the socket: {error}"))?;
    if past.invariant() && past.queries.len() == 1 {
        Ok(())
    } else {
        Err(format!(
            "a read naming 1,000 chunks is not refused EMBEDDED_INVARIANT and holds {} queries",
            past.queries.len()
        ))
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a whole set naming two digests refuses the read, and its
/// next agreeing set lands.
fn disagreed() -> Result<(), String> {
    let mut disagreed = Deployment::open()?;
    disagreed.transition(1, 1, 2, false, false)?;
    disagreed.disagree = true;
    disagreed
        .transition(2, 2, 2, false, false)
        .map_err(|error| {
            format!("a whole set of chunks naming two digests restarts the socket: {error}")
        })?;
    if !disagreed.invariant() {
        return Err(
            "a whole set of chunks naming two digests is not refused EMBEDDED_INVARIANT".to_owned(),
        );
    }
    disagreed.disagree = false;
    disagreed.transition(3, 3, 2, true, false)?;
    if disagreed.landed(3)? {
        Ok(())
    } else {
        Err("a read refused for disagreeing chunks never lands its next agreeing set".to_owned())
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a set naming two counts refuses the read.
fn conflicted() -> Result<(), String> {
    let mut conflicted = Deployment::open()?;
    conflicted.transition(1, 1, 2, false, false)?;
    conflicted.counts.insert(1, 3);
    conflicted.transition(2, 2, 2, false, false)?;
    if conflicted.invariant() {
        Ok(())
    } else {
        Err("a set of chunks naming counts 2 and 3 is not refused EMBEDDED_INVARIANT".to_owned())
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a joined read keeps no text.
fn consumed() -> Result<(), String> {
    let mut consumed = Deployment::open()?;
    consumed.rows = 1_000_000;
    let (usage, landed) = HEAP.measure(|| -> Result<bool, String> {
        consumed.transition(1, 1, 1, false, false)?;
        consumed.sent.clear();
        consumed.landed(1)
    });
    if landed? && usage.live < 100_000 {
        Ok(())
    } else {
        Err(format!(
            "a landed and lifted one-chunk read of 1 MB keeps {} bytes live",
            usage.live
        ))
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a failed chunk answers the read's failure, and its
/// recovery to the value it had, the joined chunk beside it never sent again, lands.
fn failed() -> Result<(), String> {
    let mut failed = Deployment::open()?;
    failed.transition(1, 1, 2, false, false)?;
    failed.transition(2, 2, 2, true, false)?;
    if !failed.landed(2)? {
        return Err("a set run at one snapshot never lands".to_owned());
    }
    failed.failing = vec![1];
    failed.transition(3, 2, 2, true, false)?;
    match failed.client.lift(failed.subscriber) {
        Some(FunctionResult::Value(_)) => {
            return Err(
                "a read whose chunk 1 failed answers its last whole over the failure".to_owned(),
            );
        }
        Some(_) => {}
        None => return Err("a read whose chunk 1 failed answers nothing".to_owned()),
    }
    failed.failing.clear();
    failed.transition(4, 2, 2, true, false)?;
    failed.transition(5, 2, 2, false, false)?;
    if failed.landed(2)? {
        Ok(())
    } else {
        Err("a read whose failed chunk recovered beside a joined chunk never lands".to_owned())
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a failed chunk recovers as its sibling turns unreadable,
/// and the sibling read again lands the set, the recovered chunk never sent again.
fn unreadable() -> Result<(), String> {
    let mut unreadable = Deployment::open()?;
    unreadable.transition(1, 1, 2, false, false)?;
    unreadable.transition(2, 2, 2, true, false)?;
    unreadable.failing = vec![1];
    unreadable.transition(3, 2, 2, true, false)?;
    unreadable.failing.clear();
    unreadable.malformed = Some(0);
    unreadable.transition(4, 2, 2, true, false)?;
    if !unreadable.invariant() {
        return Err("a set with an unreadable chunk is not refused EMBEDDED_INVARIANT".to_owned());
    }
    unreadable.malformed = None;
    unreadable.transition(5, 2, 2, true, false)?;
    unreadable.transition(6, 2, 2, false, false)?;
    if unreadable.landed(2)? {
        Ok(())
    } else {
        Err("a set whose unreadable chunk is read again never lands".to_owned())
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a set whose chunks fail shrinks to one chunk, its later
/// chunk answering first while the open answers unchanged, and lands once its first chunk does.
fn singleton() -> Result<(), String> {
    let mut singleton = Deployment::open()?;
    singleton.transition(1, 1, 2, false, false)?;
    singleton.transition(2, 2, 2, true, false)?;
    singleton.failing = vec![0, 1];
    singleton.transition(3, 3, 1, true, false)?;
    singleton.failing = vec![0];
    singleton.transition(4, 3, 1, true, false)?;
    singleton.failing.clear();
    singleton.transition(5, 3, 1, true, false)?;
    singleton.transition(6, 3, 1, false, false)?;
    let landed = singleton.landed(3)?;
    if landed && singleton.queries.len() == 1 {
        Ok(())
    } else {
        Err(format!(
            "a failed set shrunk to one chunk {}lands and holds {} queries",
            if landed { "" } else { "never " },
            singleton.queries.len()
        ))
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a landed text that changes under the digest it named
/// refuses the read, alone or in a set Convex sends only the changed chunk of.
fn respelled() -> Result<(), String> {
    let mut alone = Deployment::open()?;
    alone.transition(1, 1, 1, false, false)?;
    if !alone.landed(1)? {
        return Err("a one-chunk read never lands".to_owned());
    }
    alone.digest_of = Some(1);
    alone.transition(2, 2, 1, true, false)?;
    if !alone.invariant() {
        return Err(
            "a landed chunk whose text changes under its digest is not refused EMBEDDED_INVARIANT"
                .to_owned(),
        );
    }
    let mut set = Deployment::open()?;
    set.transition(1, 1, 2, false, false)?;
    set.transition(2, 2, 2, true, false)?;
    set.digest_of = Some(2);
    set.transition(3, 3, 2, true, false)?;
    set.transition(4, 3, 2, false, false)?;
    if set.invariant() {
        Ok(())
    } else {
        Err(
            "a landed set whose chunk 0 changes under its digest is not refused EMBEDDED_INVARIANT"
                .to_owned(),
        )
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a landed set rerun at its count with no seed and clock
/// refuses the read.
fn undrawn() -> Result<(), String> {
    let mut set = Deployment::open()?;
    set.transition(1, 1, 2, false, false)?;
    set.transition(2, 2, 2, true, false)?;
    set.undrawn = true;
    set.transition(3, 3, 2, true, false)?;
    if set.invariant() {
        Ok(())
    } else {
        Err(
            "a landed set rerun with no seed and clock is not refused EMBEDDED_INVARIANT"
                .to_owned(),
        )
    }
}

/// docs/spec/sync/pages.yaml, Chunked: chunks naming two counts refuse the read beside a failure.
fn disordered() -> Result<(), String> {
    let mut disordered = Deployment::open()?;
    disordered.transition(1, 1, 3, false, false)?;
    disordered.transition(2, 2, 3, true, false)?;
    disordered.counts.insert(1, 2);
    disordered.failing = vec![2];
    disordered.transition(3, 3, 3, true, false)?;
    if disordered.invariant() {
        Ok(())
    } else {
        Err(
            "chunks naming two counts beside a failed chunk are not refused EMBEDDED_INVARIANT"
                .to_owned(),
        )
    }
}

/// docs/spec/sync/pages.yaml, Chunked: a change the open answers anew is a new evaluation, whose
/// seed and clock a fresh set runs at, the old set let go, whether the deployment answers the old
/// set's chunks over the newer data or refuses them.
fn frozen() -> Result<(), String> {
    for sealed in [false, true] {
        let mut set = Deployment::open()?;
        set.sealed = sealed;
        set.transition(1, 1, 2, false, false)?;
        set.transition(2, 1, 2, false, false)?;
        let first = set.landed(1)?;
        set.transition(3, 3, 2, true, false)?;
        let fresh = set.landed(3)?;
        if !(first && fresh && set.queries.len() == 3) {
            return Err(format!(
                "a set {} at its old seed and clock once its open answered a change anew {}lands the change at the open's new clock, holding {} queries",
                if sealed { "refused" } else { "answered" },
                if fresh { "" } else { "never " },
                set.queries.len()
            ));
        }
    }
    Ok(())
}

/// docs/spec/sync/pages.yaml, Chunked
fn chunks() -> Result<(), String> {
    let red = [
        grown(),
        shrunk(),
        past(),
        disagreed(),
        conflicted(),
        consumed(),
        failed(),
        unreadable(),
        singleton(),
        respelled(),
        disordered(),
        undrawn(),
        frozen(),
    ]
    .into_iter()
    .filter_map(Result::err)
    .collect::<Vec<_>>();
    if !red.is_empty() {
        return Err(red.join("; "));
    }
    println!(
        "edge: a read's chunks land at one snapshot, shrink in any order, refuse the read EMBEDDED_INVARIANT past the bound, at two digests or two counts without a restart, are let go once joined, answer a failed chunk's failure and land its recovery, an unreadable sibling's and a failed shrink's, refuse a text changed under its digest and two counts beside a failure, and run a change the open answers anew as a fresh set at its new seed and clock"
    );
    Ok(())
}

pub fn run() -> ExitCode {
    let mut green = true;
    for (gate, ran) in [
        ("edge parity", parity()),
        ("edge chunks", chunks()),
        (
            "edge updates",
            [5, 3_400]
                .into_iter()
                .try_for_each(|n| hosted(n).and_then(|()| held(n))),
        ),
    ] {
        let error = ran.err();
        green &= error.is_none();
        println!(
            "gate {}",
            serde_json::json!({ "gate": gate, "pass": error.is_none(), "error": error })
        );
    }
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
