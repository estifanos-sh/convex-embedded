//! The chunk core's gates (`packages/embedded/bench/run.ts --race gates --rows parity`):
//!
//! - `chunk search <seeds>` runs the adversarial search over every config and prints one
//!   line each, with a digest of every seed's final chunks and router;
//! - `chunk marks <seeds>` runs the same search with mark ops and its mark oracle;
//! - `chunk hostile` folds one row naming 1,000,000 offsets over 10 chars in 10 segments, as a
//!   delete and as a mark: the segments walked must not pass the segments held;
//! - `chunk ahead` folds a session's return by hand in a text, a list and a tree: ahead deletes,
//!   drops and moves before the rows that place what they name, a re-key between, then those rows;
//!   each line is the view, the kept and met counts and a digest (`chunk/ahead.rs`);
//! - `chunk lists <seeds>` runs the lists search (`lists.rs`) over every config with the
//!   identity oracle and prints one line each, with a digest of every seed's final chunks, router
//!   and id index;
//! - `chunk laws` counts the engine's cost laws on the chunk core
//!   (`chunk/laws.rs`): each a `gate` line at N and 10N, red past its bound;
//! - `chunk trees <seeds>` runs the trees search (`trees.rs`) over every config with the
//!   identity oracle (each standing node once, its parent, key and value as the commit-order rule
//!   says, the fold's flips the oracle's, every device's mirror the head) and prints one line
//!   each;
//! - `chunk keyed <seeds>` runs the keyed search (`keyed.rs`) over every config with
//!   its intent oracle (a count the sum of every increment meant, each set member and value as the
//!   last committed write meant it) and prints one line each;
//! - `chunk keyedhostile` reads a count's difference at and past 2^53 - 1, reaches, unsets and
//!   assigns a nested container's key and sums a count past 2^53, and a set member's key reads
//!   back (empty and `__proto__` field names, only minimal int64 keys) while a commit timestamp
//!   member is refused;
//! - `chunk oracle <fixture> [plain]` folds the keyed register's Lean fixtures (`lean/fixtures`)
//!   through the keyed containers in each commit order, rank order and device order, one line a
//!   sequence as `lake exe oracle register` prints its folds (`chunk/oracle.rs`); `plain` folds every
//!   record unframed, which must differ from the oracle;
//! - `chunk kinds <seeds>` runs every kind's field, an object's nested containers among them,
//!   through `fold::render` and `fold::diff` (`kinds.rs`): a lone writer's every write renders back
//!   as written, and one line a config with a digest of every render, row and chunk.
//!
//! Each prints its report line last, the size beside its counted cause
//! (`docs/engineering/size.yaml`: size is reported, never gated).

mod ahead;
mod hostile;
mod keyed;
mod kinds;
#[cfg(not(target_arch = "wasm32"))]
mod laws;
mod lists;
mod oracle;
#[cfg(not(target_arch = "wasm32"))]
mod replica;
mod search;
mod trees;
mod world;

fn searched(command: &str, seeds: &str) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let marks = command == "marks";
    let mut failed = 0;
    for config in &search::CONFIGS {
        let line = search::search(config, seeds, marks)?;
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk {command}: {failed} failing runs"))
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

fn listed(seeds: &str) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let mut failed = 0;
    for config in &lists::CONFIGS {
        let line = lists::search(config, seeds)?;
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk lists: {failed} failing runs"))
    }
}

fn treed(seeds: &str) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let mut failed = 0;
    for config in &trees::CONFIGS {
        let line = trees::search(config, seeds)?;
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk trees: {failed} failing runs"))
    }
}

fn keyed(seeds: &str) -> Result<(), String> {
    let seeds: u32 = seeds.parse().map_err(|error| format!("{seeds}: {error}"))?;
    let mut failed = 0;
    for config in &keyed::CONFIGS {
        let line = keyed::search(config, seeds);
        failed += line
            .get("failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        println!("{line}");
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(format!("chunk keyed: {failed} failing runs"))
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

pub(crate) fn run(arguments: &[String]) -> Result<(), String> {
    match arguments {
        [command, seeds, rest @ ..] if command == "search" || command == "marks" => {
            searched(command, seeds)
        }
        [command] if command == "hostile" => hostile(),
        [command] if command == "ahead" => ahead::run()
            .and_then(|right| right.then_some(()).ok_or_else(|| "chunk ahead: a view or a count differs".to_owned())),
        [command, seeds, rest @ ..] if command == "lists" => listed(seeds),
        #[cfg(not(target_arch = "wasm32"))]
        [command, rest @ ..] if command == "laws" => laws::run(rest.first().map(String::as_str)),
        [command, seeds, rest @ ..] if command == "trees" => treed(seeds),
        [command, seeds, rest @ ..] if command == "keyed" => keyed(seeds),
        [command] if command == "keyedhostile" => keyedhostile(),
        [command, path, rest @ ..] if command == "oracle" => oracle::run(path, rest.first()),
        [command, seeds] if command == "kinds" => kinds::run(
            seeds
                .parse()
                .map_err(|error| format!("{seeds}: {error}"))?,
        ),
        _ => Err(
            "usage: chunk search <seeds> | chunk marks <seeds> | chunk hostile | chunk ahead | chunk lists <seeds> | chunk laws | chunk trees <seeds> | chunk keyed <seeds> | chunk keyedhostile | chunk oracle <fixture> [plain] | chunk kinds <seeds>"
                .to_owned(),
        ),
    }
}
