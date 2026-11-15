//! The chunk core's gates and the parity its TypeScript port is held to
//! (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `chunk search <seeds> [control]` runs k4fix.md's adversarial search over every config and
//!   prints one line each, with a digest of every seed's final chunks and router; `control` seats
//!   re-keyed incarnations at the router's end, which must fail. `bench/walker.ts chunk search`
//!   prints the same lines;
//! - `chunk codec` encodes chunks with mark sections from seeded stretches in any order, and rows
//!   and answers, one line each with their bytes in hex; `bench/walker.ts chunk codec` prints the
//!   same lines;
//! - `chunk typing` counts typists with the real codec (bytes a live char, at most 1.80 on typing);
//! - `chunk containers` counts build2.md §5's 2,000-node tree in its inline layout, within 1.5x of
//!   the spike's counts.

mod codec;
mod containers;
mod search;
mod typing;
mod world;

use typing::{typists, Typists, RULES};

fn ratio(value: &serde_json::Value, key: &str) -> f64 {
    value
        .get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(f64::NAN)
}

fn typing() -> Result<(), String> {
    let mut red = Vec::new();
    for (rule, bound) in RULES {
        let rows: &[(usize, usize, f64)] = if rule == "1k" {
            &[(10, 2000, 0.05), (100, 200, 0.05)]
        } else {
            &[
                (10, 200, 0.05),
                (10, 2000, 0.05),
                (100, 20, 0.05),
                (100, 200, 0.05),
                (10, 200, 0.5),
                (10, 2000, 0.5),
                (100, 200, 0.5),
            ]
        };
        for &(writers, ops, deletes) in rows {
            let line = typists(&Typists {
                writers,
                ops,
                deletes,
                bound,
                rule,
                seed: 2000,
            })?;
            let bytes = ratio(&line, "chunkBytes/liveChar");
            if deletes < 0.5 && rule != "1k" && (bytes.is_nan() || bytes > 1.80) {
                red.push(format!("{rule} {writers}w x {ops}: {bytes} B a live char"));
            }
            println!("{line}");
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "chunk typing past 1.80 B a live char: {}",
            red.join("; ")
        ))
    }
}

/// build2.md's inline row at 2,000 nodes and 100 writers.
const SPIKE: [(&str, f64); 5] = [
    ("docsACheck", 4.0),
    ("chunkBytesACheck", 192.0),
    ("routerBytesACheck", 68.0),
    ("docsAFold", 278.8),
    ("bytesWrittenARecord", 358.0),
];

fn containers() -> Result<(), String> {
    let mut red = Vec::new();
    for (nodes, writers) in [(200, 10), (2000, 10), (200, 100), (2000, 100)] {
        let line = containers::containers(nodes, writers, 200)?;
        println!("{line}");
        if nodes == 2000 && writers == 100 {
            for (key, spike) in SPIKE {
                let got = ratio(&line, key);
                if got.is_nan() || got > spike * 1.5 {
                    red.push(format!("{key} {got} against {spike}"));
                }
            }
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "chunk containers past 1.5x of build2 §5: {}",
            red.join("; ")
        ))
    }
}

pub(crate) fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, seeds, rest @ ..] if command == "search" => {
            let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
            let control = rest.first().is_some_and(|flag| flag == "control");
            let mut failed = 0;
            for config in &search::CONFIGS {
                let line = search::search(config, seeds, control)?;
                failed += line
                    .get("failures")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(1);
                println!("{line}");
            }
            match (control, failed) {
                (false, 0) | (true, 1..) => Ok(()),
                (false, _) => Err(format!("chunk search: {failed} failing runs")),
                (true, 0) => Err("chunk search: the control found nothing".to_owned()),
            }
        }
        [command] if command == "codec" => codec::run(),
        [command] if command == "typing" => typing(),
        [command] if command == "containers" => containers(),
        _ => Err(
            "usage: chunk search <seeds> [control] | chunk codec | chunk typing | chunk containers"
                .to_owned(),
        ),
    }
}
