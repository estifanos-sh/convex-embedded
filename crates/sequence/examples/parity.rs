//! The Rust half of the walker's parity harness (`tool bench --race merge`):
//!
//! - `parity replay [--list] <trace.json>...` replays each editing trace from nothing and prints
//!   one JSON line per trace: its events, the operations the replay emitted and their digest, the
//!   content's digest, whether it is the trace's `endContent`, the time, and the content at some
//!   earlier versions rendered from the head and checked against a replay to each. `--list`
//!   replays it as a list whose items' values are the trace's characters;
//! - `parity generate <seed> <events> <writers> <out.json>` writes a concurrent history in the
//!   concurrent-trace format: writers editing their own branches, merging each other's work at
//!   random, often inserting into the gap another writer is typing in, so concurrent insertions
//!   meet in one gap and the tie-break decides. Its `endContent` is every branch merged.
//!
//! `packages/embedded/bench/walker.ts` is the TypeScript half; both replay with the log sequence
//! as the tie-break and must print the same digests.

use std::process::ExitCode;
use std::time::Instant;

use sequence::{Branch, Event as Edit, Length, Log, Lv, Out, Sequence, Walker};
use serde_json::{json, Value as Json};

#[path = "parity/v2.rs"]
mod v2;

/// FNV-1a over 32 bits, as the TypeScript half computes it.
struct Digest(u32);

impl Digest {
    fn new() -> Self {
        Self(0x811c_9dc5)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u32::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
    }

    fn outs<C: Element>(outs: &[Out<C>]) -> u32 {
        let mut digest = Self::new();
        for out in outs {
            match out {
                Out::Insert { pos, content } => {
                    digest.bytes(&[1]);
                    digest.bytes(&pos.to_le_bytes());
                    for element in content {
                        element.digest(&mut digest);
                    }
                    digest.bytes(&[0xff]);
                }
                Out::Delete { pos, len } => {
                    digest.bytes(&[2]);
                    digest.bytes(&pos.to_le_bytes());
                    digest.bytes(&len.to_le_bytes());
                }
            }
        }
        digest.0
    }

    fn elements<C: Element>(elements: &[C]) -> u32 {
        let mut digest = Self::new();
        for element in elements {
            element.digest(&mut digest);
        }
        digest.0
    }
}

/// What a replayed sequence holds: a text's characters, or a list's items, whose value here is
/// the trace's character.
trait Element: Clone + PartialEq {
    fn of(character: char) -> Self;
    fn digest(&self, digest: &mut Digest);
}

impl Element for char {
    fn of(character: char) -> Self {
        character
    }

    fn digest(&self, digest: &mut Digest) {
        digest.bytes(self.encode_utf8(&mut [0; 4]).as_bytes());
    }
}

impl Element for u32 {
    fn of(character: char) -> Self {
        Self::from(character)
    }

    fn digest(&self, digest: &mut Digest) {
        digest.bytes(&self.to_le_bytes());
    }
}

/// A branch's content: a text's rope, or a list's items.
trait Content<C>: Sequence<C> {
    fn empty() -> Self;
    fn elements(&self) -> Vec<C>;
}

impl Content<char> for jumprope::JumpRope {
    fn empty() -> Self {
        Self::new()
    }

    fn elements(&self) -> Vec<char> {
        self.to_string().chars().collect()
    }
}

impl Content<u32> for Vec<u32> {
    fn empty() -> Self {
        Self::new()
    }

    fn elements(&self) -> Vec<u32> {
        self.clone()
    }
}

/// A trace's log, each transaction standing on its parents' frontiers (the one before it, in a
/// sequential trace), and each transaction's frontier. A patch's fourth element, when it is text,
/// is what its deletion removed.
fn log<C: Element>(loaded: &Json) -> Option<(Log<C>, Vec<Vec<Lv>>)> {
    let mut log = Log::new();
    let mut lasts: Vec<Vec<Lv>> = Vec::new();
    for (at, txn) in loaded["txns"].as_array()?.iter().enumerate() {
        let mut parents: Vec<Lv> = match txn["parents"].as_array() {
            Some(named) => {
                let union: Vec<Lv> = named
                    .iter()
                    .filter_map(|parent| lasts.get(usize::try_from(parent.as_u64()?).ok()?))
                    .flatten()
                    .copied()
                    .collect();
                if named.len() > 1 {
                    log.history().dominators(&union)
                } else {
                    union
                }
            }
            None => at
                .checked_sub(1)
                .and_then(|before| lasts.get(before))
                .cloned()
                .unwrap_or_default(),
        };
        for patch in txn["patches"].as_array()? {
            let pos = u32::try_from(patch[0].as_u64()?).ok()?;
            let remove = u32::try_from(patch[1].as_u64()?).ok()?;
            let insert: Vec<C> = patch[2].as_str()?.chars().map(C::of).collect();
            if remove > 0 {
                let deleted = Edit::Delete {
                    pos,
                    len: remove,
                    forward: true,
                    content: patch[3]
                        .as_str()
                        .map_or_else(Vec::new, |text| text.chars().map(C::of).collect()),
                };
                let start = log.push(&parents, deleted);
                parents = vec![start + remove - 1];
            }
            if !insert.is_empty() {
                let len = u32::try_from(insert.len()).ok()?;
                let start = log.push(
                    &parents,
                    Edit::Insert {
                        pos,
                        content: insert,
                    },
                );
                parents = vec![start + len - 1];
            }
        }
        lasts.push(parents);
    }
    Some((log, lasts))
}

/// Render the content at some transactions' frontiers from the head, and check each against a
/// replay to that frontier from nothing: how many it rendered, their digest, and whether every
/// one matched. Traces whose deletions kept no content render nothing.
fn renders<C: Element, S: Content<C>>(
    log: &Log<C>,
    lasts: &[Vec<Lv>],
    head: &[C],
) -> (usize, u32, bool) {
    let heads = log.graph().heads().to_vec();
    let step = (lasts.len() / 40).max(1);
    let mut digest = Digest::new();
    let mut count = 0;
    let mut matches = true;
    for version in lasts.iter().step_by(step) {
        let Some(rendered) = Walker::render(log, &heads, head, Length::Branch(head.len()), version)
        else {
            return (0, 0, true);
        };
        let mut fresh: Branch<S> = Branch::new(S::empty(), Vec::new());
        fresh.merge(log, version);
        matches &= rendered == fresh.content.elements();
        for element in &rendered {
            element.digest(&mut digest);
        }
        digest.bytes(&[0xff]);
        count += 1;
    }
    (count, digest.0, matches)
}

fn replay<C: Element, S: Content<C>>(path: &str) -> Result<Json, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let loaded: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    let (log, lasts) = log(&loaded).ok_or_else(|| format!("{path}: not an editing trace"))?;
    let started = Instant::now();
    let mut outs = Vec::new();
    let branch = Branch::checkout(&log, S::empty(), &mut outs);
    let ms = started.elapsed().as_secs_f64() * 1e3;
    let head = branch.content.elements();
    let (rendered, render_digest, render_matches) = renders::<C, S>(&log, &lasts, &head);
    let end: Vec<C> = loaded["endContent"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .map(C::of)
        .collect();
    Ok(json!({
        "renders": rendered,
        "renderDigest": render_digest,
        "renderMatches": render_matches,
        "trace": path,
        "events": log.graph().next(),
        "outputs": outs.len(),
        "digest": Digest::outs(&outs),
        "text": Digest::elements(&head),
        "end": head == end,
        "ms": ms,
    }))
}

/// A seeded xorshift, so a history is the same on every run of one seed.
struct Random(u64);

impl Random {
    const fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next() % bound
        }
    }
}

struct Writer {
    branch: Branch<jumprope::JumpRope>,
    /// Where it last typed, so a later edit often lands in the same gap.
    cursor: u32,
}

#[expect(clippy::too_many_lines, reason = "one generator, its steps in order")]
fn generate(seed: u64, events: u32, writers: usize, out: &str) -> Result<(), String> {
    let mut random = Random(seed.max(1));
    let mut log: Log<char> = Log::new();
    let mut team: Vec<Writer> = (0..writers)
        .map(|_| Writer {
            branch: Branch::new(jumprope::JumpRope::new(), Vec::new()),
            cursor: 0,
        })
        .collect();
    let mut txns: Vec<Json> = Vec::new();
    // The transaction each event version ends.
    let mut ending: std::collections::HashMap<Lv, usize> = std::collections::HashMap::new();
    let alphabet: Vec<char> = "abcdefghij".chars().collect();
    while log.graph().next() < events {
        let who = usize::try_from(random.below(writers as u64)).unwrap_or(0);
        // A writer catches up with everything written so far, as a client of the sequencer does,
        // or now and then with one other writer's branch, as peers would.
        match random.below(6) {
            0 | 1 => {
                let heads = log.graph().heads().to_vec();
                team[who].branch.merge(&log, &heads);
            }
            2 => {
                let other = usize::try_from(random.below(writers as u64)).unwrap_or(0);
                let version = team[other].branch.version.clone();
                team[who].branch.merge(&log, &version);
            }
            _ => {}
        }
        let writer = &mut team[who];
        let len = u32::try_from(writer.branch.content.len_chars()).unwrap_or(0);
        let gap = match random.below(3) {
            0 => writer.cursor.min(len),
            1 => len,
            _ => u32::try_from(random.below(u64::from(len) + 1)).unwrap_or(0),
        };
        let parents = writer.branch.version.clone();
        let named: Vec<Json> = parents
            .iter()
            .filter_map(|parent| ending.get(parent))
            .map(|txn| json!(txn))
            .collect();
        let edit = if len > 0 && random.below(3) == 0 {
            let pos = gap.min(len - 1);
            let remove =
                u32::try_from(random.below(u64::from((len - pos).min(4))) + 1).unwrap_or(1);
            let removed: String = writer
                .branch
                .content
                .to_string()
                .chars()
                .skip(pos as usize)
                .take(remove as usize)
                .collect();
            writer
                .branch
                .content
                .remove(pos as usize..(pos + remove) as usize);
            writer.cursor = pos;
            (pos, remove, String::new(), removed)
        } else {
            let count = random.below(4) + 1;
            let text: String = (0..count)
                .map(|_| {
                    alphabet[usize::try_from(random.below(alphabet.len() as u64)).unwrap_or(0)]
                })
                .collect();
            writer.branch.content.insert(gap as usize, &text);
            writer.cursor = gap + u32::try_from(count).unwrap_or(0);
            (gap, 0, text, String::new())
        };
        let (pos, remove, text, removed) = edit;
        let mut version = parents;
        if remove > 0 {
            let deleted = Edit::Delete {
                pos,
                len: remove,
                forward: true,
                content: removed.chars().collect(),
            };
            let start = log.push(&version, deleted);
            version = vec![start + remove - 1];
        }
        if !text.is_empty() {
            let content: Vec<char> = text.chars().collect();
            let len = u32::try_from(content.len()).unwrap_or(0);
            let start = log.push(&version, Edit::Insert { pos, content });
            version = vec![start + len - 1];
        }
        writer.branch.version.clone_from(&version);
        ending.insert(version[0], txns.len());
        txns.push(json!({
            "parents": named,
            "agent": who,
            "patches": [[pos, remove, text, removed]],
        }));
    }
    let mut whole: Branch<jumprope::JumpRope> = Branch::new(jumprope::JumpRope::new(), Vec::new());
    for writer in &team {
        whole.merge(&log, &writer.branch.version);
    }
    let trace = json!({
        "kind": "concurrent",
        "endContent": whole.content.to_string(),
        "numAgents": writers,
        "txns": txns,
    });
    std::fs::write(out, trace.to_string()).map_err(|error| format!("{out}: {error}"))
}

fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, flag, traces @ ..] if command == "replay" && flag == "--list" => {
            for trace in traces {
                println!("{}", replay::<u32, Vec<u32>>(trace)?);
            }
            Ok(())
        }
        [command, traces @ ..] if command == "replay" => {
            for trace in traces {
                println!("{}", replay::<char, jumprope::JumpRope>(trace)?);
            }
            Ok(())
        }
        [command, reclaims, every, rich, writers, k, traces @ ..]
            if command == "v2" && reclaims == "reclaims" && rich == "rich" =>
        {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let every = every.parse::<u64>().map_err(|error| format!("{every}: {error}"))?;
            let (writers, k) = (number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, true, every)?);
            }
            Ok(())
        }
        [command, reclaims, every, writers, k, traces @ ..]
            if command == "v2" && reclaims == "reclaims" =>
        {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let every = every.parse::<u64>().map_err(|error| format!("{every}: {error}"))?;
            let (writers, k) = (number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, false, every)?);
            }
            Ok(())
        }
        [command, rich, writers, k, traces @ ..] if command == "v2" && rich == "rich" => {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let (writers, k) = (number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, true, 0)?);
            }
            Ok(())
        }
        [command, writers, k, traces @ ..] if command == "v2" => {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let (writers, k) = (number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, false, 0)?);
            }
            Ok(())
        }
        [command, seed, events, writers, out] if command == "generate" => {
            let number = |text: &str| text.parse::<u64>().map_err(|error| format!("{text}: {error}"));
            generate(
                number(seed)?,
                u32::try_from(number(events)?).map_err(|error| error.to_string())?,
                usize::try_from(number(writers)?).map_err(|error| error.to_string())?,
                out,
            )
        }
        _ => Err("usage: parity replay [--list] <trace.json>... | parity generate <seed> <events> <writers> <out.json>".to_owned()),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("{failure}");
            ExitCode::FAILURE
        }
    }
}
