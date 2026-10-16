//! The Rust half of the v2 engine's parity harness (`tool bench --race merge`):
//!
//! - `parity v2 [reclaims <every>] [rich] <writers> <k> <trace.json>...` types each trace as
//!   records of `writers` devices with `k` in flight (`parity/v2.rs`);
//! - `parity generate <seed> <events> <writers> <out.json>` writes a concurrent history in the
//!   concurrent-trace format: writers editing their own branches, merging each other's work at
//!   random, often inserting into the gap another writer is typing in, so concurrent insertions
//!   meet in one gap. Its `endContent` is every branch merged.
//!
//! `packages/embedded/bench/walker.ts` is the TypeScript half; both must print the same lines.

use std::process::ExitCode;

use sequence::{Branch, Event as Edit, Log, Lv};
use serde_json::{json, Value as Json};

#[path = "parity/v2.rs"]
mod v2;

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
        _ => Err("usage: parity v2 [reclaims <every>] [rich] <writers> <k> <trace.json>... | parity generate <seed> <events> <writers> <out.json>".to_owned()),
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
