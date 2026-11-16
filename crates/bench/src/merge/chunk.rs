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
//! - `chunk typing` counts typists with the real codec, its documents a check flat in writers (100
//!   writers within 1.5x of 10 at the same keystrokes); chunk bytes a live char are a report;
//! - `chunk containers` counts build2.md §5's 2,000-node tree in its inline layout, its documents a
//!   check and a fold, router bytes a check and bytes written a record within 1.5x of the spike's
//!   counts and its documents a check flat in writers; chunk bytes a check are a report.
//!
//! Each prints its report line last, the size beside its counted cause
//! (`docs/engineering/size.yaml`: size is reported, never gated).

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
    let mut report = Vec::new();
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
        let mut docs = Vec::new();
        for &(writers, ops, deletes) in rows {
            let line = typists(&Typists {
                writers,
                ops,
                deletes,
                bound,
                rule,
                seed: 2000,
            })?;
            println!("{line}");
            docs.push((
                writers * ops,
                writers,
                deletes,
                ratio(&line, "check: docs/push"),
            ));
            report.push(serde_json::json!({
                "typists": line.get("typists"),
                "chunkBytes/liveChar": line.get("chunkBytes/liveChar"),
                "keyBytes/liveChar": line.get("keyBytes/liveChar"),
                "segments": line.get("segments"),
                "keyBytes/segment": line.get("keyBytes/segment"),
                "rekeys": line.get("rekeys"),
            }));
        }
        for &(keystrokes, writers, deletes, many) in &docs {
            let few = docs.iter().find(|&&(k, w, d, _)| {
                k == keystrokes && w == writers / 10 && (d - deletes).abs() < f64::EPSILON
            });
            let Some(&(_, _, _, few)) = few else {
                continue;
            };
            if many.is_nan() || many > few * 1.5 {
                red.push(format!(
                    "{rule} {writers}w x {}: {many} documents a check against {few} at {}w",
                    keystrokes / writers,
                    writers / 10
                ));
            }
        }
    }
    println!(
        "{}",
        serde_json::json!({ "report": "chunk bytes a live char, beside their keys", "rows": report })
    );
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "chunk typing: documents a check grow with writers: {}",
            red.join("; ")
        ))
    }
}

/// build2.md's inline row at 2,000 nodes and 100 writers, for the counts that are cost, not size.
const SPIKE: [(&str, f64); 4] = [
    ("docsACheck", 4.0),
    ("routerBytesACheck", 68.0),
    ("docsAFold", 278.8),
    ("bytesWrittenARecord", 358.0),
];

fn containers() -> Result<(), String> {
    let mut red = Vec::new();
    let mut lines = Vec::new();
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
        lines.push((nodes, writers, line));
    }
    for (nodes, writers, line) in &lines {
        let few = lines
            .iter()
            .find(|(n, w, _)| n == nodes && *w == writers / 10);
        if let Some((_, _, few)) = few {
            let (many, few) = (ratio(line, "docsACheck"), ratio(few, "docsACheck"));
            if many.is_nan() || many > few * 1.5 {
                red.push(format!(
                    "docsACheck {many} at {writers} writers against {few} at {}",
                    writers / 10
                ));
            }
        }
    }
    let report: Vec<_> = lines
        .iter()
        .map(|(_, _, line)| {
            serde_json::json!({
                "containers": line.get("containers"),
                "chunkBytesACheck": line.get("chunkBytesACheck"),
                "headsACheck": line.get("headsACheck"),
                "segmentsAHeadRead": line.get("segmentsAHeadRead"),
                "keyBytesAHeadRead": line.get("keyBytesAHeadRead"),
                "keyBytesASegment": line.get("keyBytesASegment"),
            })
        })
        .collect();
    println!(
        "{}",
        serde_json::json!({ "report": "chunk bytes a check, beside the keys of the heads read", "rows": report })
    );
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "chunk containers past 1.5x of build2 §5 or growing with writers: {}",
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
