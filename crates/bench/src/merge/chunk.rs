//! The chunk core's gates and the parity its TypeScript port is held to
//! (`packages/embedded/bench/run.ts --race merge`):
//!
//! - `chunk search <seeds> [control]` runs k4fix.md's adversarial search over every config and
//!   prints one line each, with a digest of every seed's final chunks and router; `control` seats
//!   re-keyed incarnations at the router's end, which must fail. `bench/walker.ts chunk search`
//!   prints the same lines;
//! - `chunk marks <seeds> [untranslated|positional|reverse]` runs the same search with
//!   wmarkspike.md's mark ops and its mark oracle; each control must fail it, and
//!   `bench/walker.ts chunk marks` prints the same lines;
//! - `chunk hostile` folds one row naming 1,000,000 offsets over 10 chars in 10 segments, as a
//!   delete and as a mark: the segments walked must not pass the segments held. `bench/walker.ts
//!   chunk hostile` prints the same line;
//! - `chunk markcost` counts typists with a mark every 20 and every 2 keystrokes: a mark's
//!   documents a check within 1.5x at 10x keystrokes and at 10x writers; its spans, row bytes and
//!   the mark section's bytes are a report;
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
mod hostile;
mod search;
mod typing;
mod world;

use typing::{typists, Typists, RULES};
use world::Control;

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
                marks: 0,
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

fn searched(command: &str, seeds: &str, flag: Option<&String>) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let marks = command == "marks";
    let control = Control::decode(flag.map(String::as_str))
        .filter(|control| {
            if marks {
                *control != Control::Append
            } else {
                matches!(control, Control::None | Control::Append)
            }
        })
        .ok_or_else(|| format!("chunk {command}: no control {flag:?}"))?;
    let mut failed = 0;
    for config in &search::CONFIGS {
        let line = search::search(config, seeds, control, marks)?;
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    match (control == Control::None, failed) {
        (true, 0) | (false, 1..) => Ok(()),
        (true, _) => Err(format!("chunk {command}: {failed} failing runs")),
        (false, 0) => Err(format!(
            "chunk {command}: the {} control found nothing",
            control.name()
        )),
    }
}

fn hostile() -> Result<(), String> {
    let line = hostile::run()?;
    println!("{line}");
    let red: Vec<String> = ["delete", "mark"]
        .iter()
        .filter(|op| {
            let at = |key: &str| {
                line.get(**op)
                    .and_then(|row| row.get(key))
                    .and_then(serde_json::Value::as_u64)
            };
            at("walked")
                .zip(at("segments"))
                .is_none_or(|(walked, segments)| walked > segments)
        })
        .map(|op| (*op).to_owned())
        .collect();
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "chunk hostile: a {} walked past the segments it holds",
            red.join(" and a ")
        ))
    }
}

fn markcost() -> Result<(), String> {
    let mut red = Vec::new();
    let mut lines = Vec::new();
    let Some((_, bound)) = RULES.first() else {
        return Err("no rule".to_owned());
    };
    for (writers, ops) in [(10, 200), (10, 2000), (100, 20), (100, 200)] {
        for every in [20, 2] {
            let line = typists(&Typists {
                writers,
                ops,
                deletes: 0.05,
                bound: *bound,
                rule: "4k",
                seed: 2000,
                marks: every,
            })?;
            println!("{line}");
            let docs = line
                .get("marks")
                .map_or(f64::NAN, |marks| ratio(marks, "check: docs/mark"));
            lines.push((writers, ops, every, docs));
        }
    }
    for &(writers, ops, every, docs) in &lines {
        for (w, o, why) in [
            (writers, ops / 10, "10x keystrokes"),
            (writers / 10, ops * 10, "10x writers"),
        ] {
            let few = lines
                .iter()
                .find(|&&(a, b, c, _)| a == w && b == o && c == every);
            if let Some(&(_, _, _, few)) = few {
                if docs.is_nan() || docs > few * 1.5 {
                    red.push(format!(
                        "{writers}w x {ops}, a mark every {every}: {docs} documents a check against {few} at {why} fewer"
                    ));
                }
            }
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk markcost: {}", red.join("; ")))
    }
}

pub(crate) fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, seeds, rest @ ..] if command == "search" || command == "marks" => {
            searched(command, seeds, rest.first())
        }
        [command] if command == "hostile" => hostile(),
        [command] if command == "markcost" => markcost(),
        [command] if command == "codec" => codec::run(),
        [command] if command == "typing" => typing(),
        [command] if command == "containers" => containers(),
        _ => Err(
            "usage: chunk search <seeds> [control] | chunk marks <seeds> [untranslated|positional|reverse] | chunk hostile | chunk markcost | chunk codec | chunk typing | chunk containers"
                .to_owned(),
        ),
    }
}
