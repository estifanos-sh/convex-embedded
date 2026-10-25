//! The Rust half of the v2 engine's parity harness (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `parity v2 [reclaims <every>] [rich] <writers> <k> <trace.json>...` types each trace as
//!   records of `writers` devices with `k` in flight (`parity/v2.rs`);
//! - `parity generate <seed> <events> <writers> <out.json>` writes a concurrent history in the
//!   concurrent-trace format: writers editing their own texts, catching up with the head or each
//!   other at random, often inserting into the gap another writer is typing in, so concurrent
//!   insertions meet in one gap. Its `endContent` is the head each edit also landed on;
//! - `parity scale <dir>` holds the overrides quadratic's gate (`scale`).
//!
//! `packages/embedded/bench/walker.ts` is the TypeScript half; both must print the same lines.
use serde_json::{json, Value as Json};

use super::v2;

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
    /// The text it holds: the head as it last caught up, with its own edits since.
    content: Vec<char>,
    /// Where it last typed, so a later edit often lands in the same gap.
    cursor: usize,
    /// The newest transaction its text reflects.
    seen: Option<usize>,
}

fn generate(seed: u64, events: u32, writers: usize, out: &str) -> Result<(), String> {
    let mut random = Random(seed.max(1));
    let mut head: Vec<char> = Vec::new();
    let mut team: Vec<Writer> = (0..writers)
        .map(|_| Writer {
            content: Vec::new(),
            cursor: 0,
            seen: None,
        })
        .collect();
    let mut txns: Vec<Json> = Vec::new();
    let mut typed = 0u32;
    let alphabet: Vec<char> = "abcdefghij".chars().collect();
    while typed < events {
        let who = usize::try_from(random.below(writers as u64)).unwrap_or(0);
        // A writer catches up with everything written so far, as a client of the sequencer does,
        // or now and then with one other writer's text, as peers would.
        match random.below(6) {
            0 | 1 => {
                team[who].content.clone_from(&head);
                team[who].seen = txns.len().checked_sub(1);
            }
            2 => {
                let other = usize::try_from(random.below(writers as u64)).unwrap_or(0);
                let (text, last) = (team[other].content.clone(), team[other].seen);
                team[who].content = text;
                team[who].seen = last;
            }
            _ => {}
        }
        let writer = &mut team[who];
        let len = writer.content.len();
        let gap = match random.below(3) {
            0 => writer.cursor.min(len),
            1 => len,
            _ => usize::try_from(random.below(len as u64 + 1)).unwrap_or(0),
        };
        let parents: Vec<Json> = writer.seen.map(|seen| json!(seen)).into_iter().collect();
        let (pos, remove, text, removed) = if len > 0 && random.below(3) == 0 {
            let pos = gap.min(len - 1);
            let remove = usize::try_from(random.below((len - pos).min(4) as u64) + 1).unwrap_or(1);
            let removed: String = writer.content.drain(pos..pos + remove).collect();
            writer.cursor = pos;
            (pos, remove, String::new(), removed)
        } else {
            let count = usize::try_from(random.below(4) + 1).unwrap_or(1);
            let text: Vec<char> = (0..count)
                .map(|_| {
                    alphabet[usize::try_from(random.below(alphabet.len() as u64)).unwrap_or(0)]
                })
                .collect();
            writer.content.splice(gap..gap, text.iter().copied());
            writer.cursor = gap + count;
            (gap, 0, text.into_iter().collect(), String::new())
        };
        typed += u32::try_from(remove + text.chars().count()).unwrap_or(u32::MAX);
        // The head takes the edit where it lands on its own text.
        let at = pos.min(head.len());
        let cut = remove.min(head.len() - at);
        head.splice(at..at + cut, text.chars());
        writer.seen = Some(txns.len());
        txns.push(json!({
            "parents": parents,
            "agent": who,
            "patches": [[pos, remove, text, removed]],
        }));
    }
    let trace = json!({
        "kind": "concurrent",
        "endContent": head.iter().collect::<String>(),
        "numAgents": writers,
        "txns": txns,
    });
    std::fs::write(out, trace.to_string()).map_err(|error| format!("{out}: {error}"))
}

/// The quadratics audit's sixth item, held: four writers typing with 8 records in flight while a
/// fifth holds the floor with a record it never sends, so collection keeps every tombstone and the
/// other writers' overrides stand on a floor that never moves, at `n` and `10n` events. A writer's
/// branch reads only its own overrides past its pin, so the order's descents a record takes are
/// flat when those at `10n` are at most twice those at `n`.
fn scale(dir: &str) -> Result<(), String> {
    let mut per = Vec::new();
    for events in [2_000u32, 20_000] {
        let path = format!("{dir}/scale-{events}.json");
        generate(0x5eed, events, 5, &path)?;
        let (records, reads) = v2::held(&path, 5, 8)?;
        let records = records.max(1);
        per.push(reads / records);
    }
    let flat = crate::scale::flat(
        6,
        "overrides",
        "order reads a record",
        2_000,
        per[0],
        per[1],
    );
    if flat {
        Ok(())
    } else {
        Err("scale overrides: not flat".to_owned())
    }
}

pub(crate) fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, origin, own, ks] if command == "v2" && origin == "origin" => {
            let ks = ks
                .split(',')
                .map(|k| k.parse::<usize>().map_err(|error| format!("{k}: {error}")))
                .collect::<Result<Vec<_>, _>>()?;
            for line in v2::origin(&ks, own)? {
                println!("{line}");
            }
            Ok(())
        }
        [command, void, limit, writers, k, traces @ ..] if command == "v2" && void == "void" => {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let (limit, writers, k) = (number(limit)?, number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, false, 0, Some(limit))?);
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
                println!("{}", v2::replay(trace, writers, k, true, every, None)?);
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
                println!("{}", v2::replay(trace, writers, k, false, every, None)?);
            }
            Ok(())
        }
        [command, rich, writers, k, traces @ ..] if command == "v2" && rich == "rich" => {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let (writers, k) = (number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, true, 0, None)?);
            }
            Ok(())
        }
        [command, writers, k, traces @ ..] if command == "v2" => {
            let number = |text: &str| text.parse::<usize>().map_err(|error| format!("{text}: {error}"));
            let (writers, k) = (number(writers)?, number(k)?);
            for trace in traces {
                println!("{}", v2::replay(trace, writers, k, false, 0, None)?);
            }
            Ok(())
        }
        [command, dir] if command == "scale" => scale(dir),
        [command, seed, events, writers, out] if command == "generate" => {
            let number = |text: &str| text.parse::<u64>().map_err(|error| format!("{text}: {error}"));
            generate(
                number(seed)?,
                u32::try_from(number(events)?).map_err(|error| error.to_string())?,
                usize::try_from(number(writers)?).map_err(|error| error.to_string())?,
                out,
            )
        }
        _ => Err("usage: parity v2 [reclaims <every>] [rich] <writers> <k> <trace.json>... | parity generate <seed> <events> <writers> <out.json> | parity scale <dir>".to_owned()),
    }
}
