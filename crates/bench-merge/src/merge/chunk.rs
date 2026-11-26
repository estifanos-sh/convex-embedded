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
//! - `chunk ahead` folds a session's return by hand in a text, a list and a tree: ahead deletes,
//!   drops and moves before the rows that place what they name, a re-key between, then those rows;
//!   each line is the view, the kept and met counts and a digest, `bench/walker.ts chunk ahead`
//!   prints the same lines (`chunk/ahead.rs`);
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
//!   counts and its documents a check flat in writers; chunk bytes a check are a report;
//! - `chunk lists <seeds> [key]` runs the lists search (`lists.rs`) over every config with the
//!   identity oracle and prints one line each, with a digest of every seed's final chunks, router
//!   and id index; `key` routes drops, moves and sets by the key their author saw, which must fail.
//!   `bench/walker.ts chunk lists` prints the same lines;
//! - `chunk listcost` counts build2.md §5's lists with real chunks and whole-array writes at 2,000
//!   and 20,000 items and 10 and 100 writers: documents an op within 1.5x of the spike's 3.85 and
//!   within 1.5x at 10x items and at 10x writers, no duplicate, one move a moving write; and two
//!   rows over time (one write putting 2,000 items, then sets of them; set-only items beside puts
//!   that re-key their chunks): documents an op within 1.5x of the spike's and the last rounds'
//!   within 1.5x of the first's;
//! - `chunk held` counts lane 7's held field (`storage::held`): install, view and read at N and
//!   10N, pending records held as anchors, and the offline nest (`chunk/held.rs`);
//! - `chunk laws` counts the engine's cost laws on the chunk core
//!   (`chunk/laws.rs`): each a `gate` line at N and 10N, red past its bound;
//! - `chunk trees <seeds> [cycles]` runs the trees search (`trees.rs`) over every config with the
//!   identity oracle (each standing node once, its parent, key and value as the commit-order rule
//!   says, the fold's flips the oracle's, every device's mirror the head) and prints one line
//!   each; `cycles` folds without the cycle rule, which must fail. `bench/walker.ts chunk trees`
//!   prints the same lines;
//! - `chunk treecost` counts arch/writers/wtree.md's trees with real chunks and whole-tree writes
//!   at 2,000 and 20,000 nodes and 10 and 100 writers: documents an op within 1.5x of the spike's
//!   5.65 and within 1.5x at 10x nodes, nothing lost, duplicated or misplaced;
//! - `chunk keyed <seeds> [unordered]` runs the keyed search (`keyed.rs`) over every config with
//!   its intent oracle (a count the sum of every increment meant, each set member and value as the
//!   last committed write meant it) and prints one line each; `unordered` folds each round's rows
//!   out of commit order, which must fail. `bench/walker.ts chunk keyed` prints the same lines;
//! - `chunk keyedhostile` reads a count's difference at and past 2^53 - 1, reaches, unsets and
//!   assigns a nested container's key and sums a count past 2^53, and a set member's key reads
//!   back (empty and `__proto__` field names, only minimal int64 keys) while a commit timestamp
//!   member is refused; `bench/walker.ts chunk keyedhostile` prints the same
//!   line;
//! - `chunk keyedcost` counts an object holding a set of 2,000 and 20,000 members written by 10
//!   and 100 writers: documents an op within 1.5x at 10x members and at 10x writers, the count
//!   and the set exact;
//! - `chunk oracle <fixture> [plain]` folds the keyed register's Lean fixtures (`lean/fixtures`)
//!   through the keyed containers in each commit order, rank order and device order, one line a
//!   sequence as `lake exe oracle register` prints its folds (`chunk/oracle.rs`); `plain` folds every
//!   record unframed, which must differ from the oracle. `bench/walker.ts chunk oracle` prints
//!   the same lines;
//! - `chunk kinds <seeds>` runs every kind's field, an object's nested containers among them,
//!   through `fold::render` and `fold::diff` (`kinds.rs`): a lone writer's every write renders back
//!   as written, and one line a config with a digest of every render, row and chunk.
//!   `bench/walker.ts chunk kinds` prints the same lines;
//! - `chunk driver contract <seeds> [control]` runs lane 8's driver (`remote::held`) against a
//!   simulated deployment through the identity oracle; `chunk driver drain [unlined]` drains 1,000
//!   and 10,000 records at the Lines with no halving and no send waiting on a fold
//!   (`chunk/driver.rs`);
//! - `chunk session text <seeds> [search <seeds>]` and `chunk session items <seeds>` run a session's
//!   return (arch/p2p-h/spike-ahead.md): members author against one shared view, then each
//!   author's rows fold at a deployment that moved on, in commit order, author by author, or gated
//!   on their dependencies; one line a run and a tally of the runs whose oracle failed: a delete,
//!   a drop or a move that named nothing (`chunk/session.rs`);
//! - `chunk effects <inputs|late|heal|authz|compare|clock|retract|reorder|landed> [seeds]` runs the records3
//!   harness's cases against the real store (docs/spec/sync/peers.yaml, Effects): one view, no
//!   re-run, no write unplaced, no stamp inversion and no `Date.now` a peer's clock moved; frame
//!   and field row bytes a report (`chunk/effects.rs`).
//! - `chunk link <topology|heal|carry|lanes|restart|partial|removed|identity|reject|shared|unfiled> [seeds]`
//!   runs the link machine (`remote::link`) over every member's real store and FIFO pipes, the
//!   deployment admitting in counter order: one view, no causal violation, no record carried with
//!   every lane up, every record admitted once as lanes rise, every record pushed after every
//!   member restarts, a fork and a non-member refused `identity`, and a session's own pushes in one
//!   round trip (`chunk/link.rs`).
//!
//! Each prints its report line last, the size beside its counted cause
//! (`docs/engineering/size.yaml`: size is reported, never gated).

mod ahead;
#[cfg(not(target_arch = "wasm32"))]
mod base;
mod codec;
mod containers;
#[cfg(not(target_arch = "wasm32"))]
mod driver;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod effects;
#[cfg(not(target_arch = "wasm32"))]
mod held;
#[cfg(not(target_arch = "wasm32"))]
mod heldkinds;
mod heldruns;
mod heldsession;
mod hostile;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod kernel;
mod keyed;
mod kinds;
#[cfg(not(target_arch = "wasm32"))]
mod laws;
#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
mod link;
mod lists;
mod oracle;
#[cfg(not(target_arch = "wasm32"))]
mod replica;
mod search;
mod session;
mod trees;
mod typing;
mod world;

use typing::{RULES, Typists, typists};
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
            if let Some(&(_, _, _, few)) = few
                && (docs.is_nan() || docs > few * 1.5)
            {
                red.push(format!(
                        "{writers}w x {ops}, a mark every {every}: {docs} documents a check against {few} at {why} fewer"
                    ));
            }
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk markcost: {}", red.join("; ")))
    }
}

fn listed(seeds: &str, flag: Option<&String>) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let routing = lists::Routing::decode(flag.map(String::as_str))
        .ok_or_else(|| format!("chunk lists: no control {flag:?}"))?;
    let mut failed = 0;
    for config in &lists::CONFIGS {
        let line = lists::search(config, seeds, routing)?;
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    match (routing == lists::Routing::Id, failed) {
        (true, 0) | (false, 1..) => Ok(()),
        (true, _) => Err(format!("chunk lists: {failed} failing runs")),
        (false, 0) => Err(format!(
            "chunk lists: the {} control found nothing",
            routing.name()
        )),
    }
}

fn treed(seeds: &str, flag: Option<&String>) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let cyclic = match flag.map(String::as_str) {
        None => false,
        Some("cycles") => true,
        Some(other) => return Err(format!("chunk trees: no control {other}")),
    };
    let mut failed = 0;
    for config in &trees::CONFIGS {
        let line = trees::search(config, seeds, cyclic)?;
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    match (cyclic, failed) {
        (false, 0) | (true, 1..) => Ok(()),
        (false, _) => Err(format!("chunk trees: {failed} failing runs")),
        (true, 0) => Err("chunk trees: the cycles control found nothing".to_owned()),
    }
}

/// arch/writers/wtree.md's index layout: documents an op, the most of its eight rows.
const TREE_SPIKE: f64 = 5.65;

/// Documents an op at 2,000 and 20,000 nodes by 10 and 100 writers: red when 10x the nodes reads
/// past 1.5x the documents an op, or a row past 1.5x the spike's.
fn treecost() -> Result<(), String> {
    let mut red = Vec::new();
    for writers in [10, 100] {
        let mut docs = Vec::new();
        for nodes in [2000, 20000] {
            let line = trees::cost(nodes, writers)?;
            let n = line
                .get("docsAnOp")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(f64::INFINITY);
            for fault in [
                "duplicates",
                "lost",
                "extra",
                "misparented",
                "misplaced",
                "wrong",
            ] {
                if line.get(fault).and_then(serde_json::Value::as_u64) != Some(0) {
                    red.push(format!("{nodes} nodes, {writers} writers: {fault}"));
                }
            }
            if n > TREE_SPIKE * 1.5 {
                red.push(format!(
                    "{nodes} nodes, {writers} writers: {n} documents an op, past {}",
                    TREE_SPIKE * 1.5
                ));
            }
            docs.push(n);
            println!("{line}");
        }
        if let [small, large] = docs.as_slice()
            && *large > small * 1.5
        {
            red.push(format!(
                "{writers} writers: {small} documents an op at 2,000 nodes, {large} at 20,000"
            ));
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk treecost: {}", red.join("; ")))
    }
}

fn keyed(seeds: &str, flag: Option<&String>) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let unordered = match flag.map(String::as_str) {
        None => false,
        Some("unordered") => true,
        Some(other) => return Err(format!("chunk keyed: no control {other}")),
    };
    let mut failed = 0;
    for config in &keyed::CONFIGS {
        let line = keyed::search(config, seeds, unordered);
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    match (unordered, failed) {
        (false, 0) | (true, 1..) => Ok(()),
        (false, _) => Err(format!("chunk keyed: {failed} failing runs")),
        (true, 0) => Err("chunk keyed: the unordered control found nothing".to_owned()),
    }
}

/// Documents an op at 2,000 and 20,000 members by 10 and 100 writers: red when 10x the members or
/// the writers reads past 1.5x the documents an op, or the count or the set is not exact.
fn keyedhostile() -> Result<(), String> {
    let line = keyed::hostile()?;
    println!("{line}");
    let held = |key: &str| line.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    let wanted = [
        "boundRead",
        "negativeBoundRead",
        "nestedReached",
        "nestedUnset",
        "nestedAssignRefused",
        "sumExact",
        "emptyNameRound",
        "protoKept",
        "minimalRound",
        "nonMinimalRefused",
        "pendingRefused",
    ];
    let missed: Vec<&str> = wanted.into_iter().filter(|key| !held(key)).collect();
    let past = held("pastBoundRead") || held("pastNegativeBoundRead");
    if missed.is_empty() && !past {
        Ok(())
    } else {
        Err(format!(
            "chunk keyedhostile: red {missed:?}, past the bound read: {past}"
        ))
    }
}

fn keyedcost() -> Result<(), String> {
    let mut red = Vec::new();
    let mut lines = Vec::new();
    for (members, writers) in [(2000, 10), (20000, 10), (2000, 100), (20000, 100)] {
        let line = keyed::cost(members, writers)?;
        println!("{line}");
        for exact in ["countExact", "setExact"] {
            if line.get(exact).and_then(serde_json::Value::as_bool) != Some(true) {
                red.push(format!(
                    "{members} members, {writers} writers: {exact} false"
                ));
            }
        }
        lines.push((members, writers, ratio(&line, "docsAnOp")));
    }
    for &(members, writers, docs) in &lines {
        for (m, w, why) in [
            (members / 10, writers, "10x members"),
            (members, writers / 10, "10x writers"),
        ] {
            let few = lines.iter().find(|&&(a, b, _)| a == m && b == w);
            if let Some(&(_, _, few)) = few
                && (docs.is_nan() || docs > few * 1.5)
            {
                red.push(format!(
                        "{members} members, {writers} writers: {docs} documents an op against {few} at {why} fewer"
                    ));
            }
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk keyedcost: {}", red.join("; ")))
    }
}

/// build2.md §5's lists row: documents an op at 2,000 items and 100 writers.
const LIST_SPIKE: f64 = 3.85;

fn listcost() -> Result<(), String> {
    let mut red = Vec::new();
    let mut lines = Vec::new();
    for (items, writers) in [(2000, 10), (20000, 10), (2000, 100), (20000, 100)] {
        let line = lists::cost(items, writers)?;
        println!("{line}");
        let docs = ratio(&line, "docsAnOp");
        if docs.is_nan() || docs > LIST_SPIKE * 1.5 {
            red.push(format!(
                "{items} items, {writers} writers: {docs} documents an op against {LIST_SPIKE}"
            ));
        }
        for key in ["duplicates", "lost", "extra", "misplaced", "wrong"] {
            if line.get(key).and_then(serde_json::Value::as_u64) != Some(0) {
                red.push(format!("{items} items, {writers} writers: {key} not 0"));
            }
        }
        let moves = ratio(&line, "movesAMoveWrite");
        if moves.is_nan() || (moves - 1.0).abs() > f64::EPSILON {
            red.push(format!(
                "{items} items, {writers} writers: {moves} moves a moving write"
            ));
        }
        lines.push((items, writers, docs));
    }
    for big in [true, false] {
        let line = lists::churn(big)?;
        println!("{line}");
        let (first, last) = (
            ratio(&line, "docsAnOp first"),
            ratio(&line, "docsAnOp last"),
        );
        if first.is_nan()
            || last.is_nan()
            || last > first * 1.5
            || last.max(first) > LIST_SPIKE * 1.5
        {
            red.push(format!(
                "{}: {first} documents an op in the first 10 rounds, {last} in the last",
                line.get("churn")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("churn")
            ));
        }
    }
    for &(items, writers, docs) in &lines {
        for (i, w, why) in [
            (items / 10, writers, "10x items"),
            (items, writers / 10, "10x writers"),
        ] {
            let few = lines.iter().find(|&&(a, b, _)| a == i && b == w);
            if let Some(&(_, _, few)) = few
                && docs > few * 1.5
            {
                red.push(format!(
                        "{items} items, {writers} writers: {docs} documents an op against {few} at {why} fewer"
                    ));
            }
        }
    }
    if red.is_empty() {
        Ok(())
    } else {
        Err(format!("chunk listcost: {}", red.join("; ")))
    }
}

pub(crate) fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, seeds, rest @ ..] if command == "search" || command == "marks" => {
            searched(command, seeds, rest.first())
        }
        [command] if command == "hostile" => hostile(),
        [command] if command == "ahead" => ahead::run()
            .and_then(|right| right.then_some(()).ok_or_else(|| "chunk ahead: a view or a count differs".to_owned())),
        [command] if command == "markcost" => markcost(),
        [command] if command == "codec" => codec::run(),
        [command] if command == "typing" => typing(),
        [command, rest @ ..] if command == "session" => session::run(rest),
        [command] if command == "containers" => containers(),
        [command, seeds, rest @ ..] if command == "lists" => listed(seeds, rest.first()),
        [command] if command == "listcost" => listcost(),
        #[cfg(not(target_arch = "wasm32"))]
        [command, rest @ ..] if command == "held" => held::run(rest),
        #[cfg(not(target_arch = "wasm32"))]
        [command] if command == "laws" => laws::run(),
        [command, seeds, rest @ ..] if command == "trees" => treed(seeds, rest.first()),
        [command] if command == "treecost" => treecost(),
        [command, seeds, rest @ ..] if command == "keyed" => keyed(seeds, rest.first()),
        [command] if command == "keyedcost" => keyedcost(),
        [command] if command == "keyedhostile" => keyedhostile(),
        [command, path, rest @ ..] if command == "oracle" => oracle::run(path, rest.first()),
        [command, seeds] if command == "kinds" => kinds::run(
            seeds
                .parse()
                .map_err(|error| format!("{seeds}: {error}"))?,
        ),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        [command, case, rest @ ..] if command == "driver" && case == "kernel" => {
            kernel::gate(rest.first().map(String::as_str))
        }
        #[cfg(not(target_arch = "wasm32"))]
        [command, rest @ ..] if command == "driver" => driver::run(rest),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        [command, rest @ ..] if command == "effects" => effects::run(rest),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        [command, rest @ ..] if command == "link" => link::run_case(rest),
        _ => Err(
            "usage: chunk search <seeds> [control] | chunk marks <seeds> [untranslated|positional|reverse] | chunk hostile | chunk ahead | chunk markcost | chunk codec | chunk typing | chunk containers | chunk lists <seeds> [key] | chunk listcost | chunk laws | chunk trees <seeds> [cycles] | chunk treecost | chunk keyed <seeds> [unordered] | chunk keyedcost | chunk keyedhostile | chunk oracle <fixture> [plain] | chunk kinds <seeds>"
                .to_owned(),
        ),
    }
}
