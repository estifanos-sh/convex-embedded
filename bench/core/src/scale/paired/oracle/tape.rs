//! The oracle's driver: each history drawn in process from its own seed, a failure's class shrunk
//! to the fewest steps that still fail it, and a history replayed from its printed steps.
//!
//! `<n> <first seed>` draws `n` histories from seeds `first seed..`, shrinks the first history of
//! each failure class `reds/` does not list, replays each listed class's steps, which must
//! still fail it, and replays each planted tape, which must hold; `replay <steps>` takes a printed
//! history's steps (JSON) again, its deployment drawing from `entropy` (0 when absent).
//!
//! The deployment's random draws (an epoch, a key's secret, a nonce, a mutation id) are a
//! history's input as its steps are: a drawn history's deployment draws from its seed, a listed
//! row's from its `entropy`, so one history gives one verdict alone or after any other.

use std::process::ExitCode;

use super::{Act, Notes, STEPS};

/// A history's steps and the check that failed it, if one did.
type Ran = (Vec<Act>, Option<(&'static str, String)>);

/// `SplitMix64`, the tape's one source of choices.
struct Tape(u64);

impl Tape {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// An index into `weights` drawn in proportion to them.
    fn draw(&mut self, weights: &[u32]) -> usize {
        let total: u64 = weights.iter().map(|weight| u64::from(*weight)).sum();
        let mut at = self.next() % total.max(1);
        for (index, weight) in weights.iter().enumerate() {
            if at < u64::from(*weight) {
                return index;
            }
            at -= u64::from(*weight);
        }
        0
    }
}

/// A failure's class: its check and the first line of what it found, every word holding a digit
/// erased (a count, an id, a key), so one defect met at another page, block or device is one
/// class; the lines after the first are detail.
fn class(check: &str, found: &str) -> String {
    let found = found.lines().next().unwrap_or_default();
    let mut erased = String::with_capacity(found.len());
    let mut word = String::new();
    for char in found.chars().chain([' ']) {
        if char.is_alphanumeric() || matches!(char, '|' | '-' | '_') {
            word.push(char);
            continue;
        }
        erased.push_str(if word.chars().any(|c| c.is_ascii_digit()) {
            "#"
        } else {
            &word
        });
        word.clear();
        erased.push(char);
    }
    erased.pop();
    format!("{check} | {erased}")
}

/// What one history draws from, all chosen from its seed before its first step: its length, up to
/// [`STEPS`]; its swarm, the kinds of step it takes at all (each one in two, `quiet` always); and
/// a weight for each pair of kinds, by which a step's kind follows the one before it. A defect
/// that needs a few kinds in a run is then met by the many short histories whose swarm and pairs
/// favour that run, where one draw over every kind at once almost never makes it.
struct Plan {
    length: u32,
    swarm: u128,
    pairs: Vec<u32>,
}

impl Plan {
    fn new(tape: &mut Tape) -> Self {
        let length = 1 + u32::try_from(tape.next() % u64::from(STEPS)).unwrap_or(0);
        let swarm =
            u128::from(tape.next()) << 64 | u128::from(tape.next()) | 1 << Act::Quiet.kind();
        let pairs = (0..Act::KINDS * Act::KINDS)
            .map(|_| 1 << (tape.next() % 4))
            .collect();
        Self {
            length,
            swarm,
            pairs,
        }
    }

    /// The weight of a step of kind `next` the world offers at `weight`, after one of kind `last`.
    fn weight(&self, last: usize, next: usize, weight: u32) -> u32 {
        if self.swarm & 1 << next == 0 {
            return 0;
        }
        weight
            * self
                .pairs
                .get(last * Act::KINDS + next)
                .copied()
                .unwrap_or(1)
    }
}

/// The salt of a seed's reset tape, which draws apart from its history's own tape.
const RESET: u64 = 0x5245_5345_545F_5441;

/// One history drawn from `seed`, checked after every step; one in four seeds, drawn from the reset
/// tape, then resets its store (`Act::Rotate`, docs/spec/sync/reset.md), takes up to `STEPS / 4`
/// steps more and ends quiet, so every history the seed drew before stands as its prefix.
fn drawn(notes: &Notes, seed: u64) -> Result<Ran, String> {
    let mut rooms = notes.open(seed)?;
    let mut tape = Tape(seed);
    let plan = Plan::new(&mut tape);
    let mut last = Act::Quiet.kind();
    let mut steps = Vec::new();
    for _ in 0..plan.length {
        let choices = rooms.choices();
        let weights: Vec<u32> = choices
            .iter()
            .map(|(act, weight)| plan.weight(last, act.kind(), *weight))
            .collect();
        let Some((act, _)) = choices.into_iter().nth(tape.draw(&weights)) else {
            break;
        };
        last = act.kind();
        let failed = stepped(&mut rooms, &act);
        steps.push(act);
        if failed.is_some() {
            return Ok((steps, failed));
        }
    }
    let mut reset = Tape(seed ^ RESET);
    if reset.next() % 4 != 0 {
        return Ok((steps, None));
    }
    let after = reset.next() % u64::from(STEPS / 4);
    for index in 0..after + 2 {
        let act = if index == 0 {
            Act::Rotate
        } else if index == after + 1 {
            Act::Quiet
        } else {
            let choices = rooms.choices();
            let weights: Vec<u32> = choices
                .iter()
                .map(|(act, weight)| plan.weight(last, act.kind(), *weight))
                .collect();
            let Some((act, _)) = choices.into_iter().nth(reset.draw(&weights)) else {
                break;
            };
            act
        };
        last = act.kind();
        let failed = stepped(&mut rooms, &act);
        steps.push(act);
        if failed.is_some() {
            return Ok((steps, failed));
        }
    }
    Ok((steps, None))
}

/// `act` taken, its check's failure, or the act's own error as the `act` check.
fn stepped(rooms: &mut super::Rooms, act: &Act) -> Option<(&'static str, String)> {
    rooms.step(act).unwrap_or_else(|error| Some(("act", error)))
}

/// `steps` taken again in a fresh world drawing from `entropy`, each only where the world offers it
/// then: the steps taken and the failure they reached.
fn replayed(notes: &Notes, steps: &[Act], entropy: u64) -> Result<Ran, String> {
    let mut rooms = notes.open(entropy)?;
    let mut taken = Vec::new();
    for act in steps {
        if !rooms.choices().iter().any(|(offered, _)| offered == act) {
            continue;
        }
        let failed = stepped(&mut rooms, act);
        taken.push(act.clone());
        if failed.is_some() {
            return Ok((taken, failed));
        }
    }
    Ok((taken, None))
}

/// `steps` cut down while they still fail as class `key`: chunks deleted at halving sizes, then
/// single steps. The shortest history found.
fn shrunk(notes: &Notes, mut steps: Vec<Act>, key: &str, entropy: u64) -> Result<Vec<Act>, String> {
    let mut chunk = steps.len().div_ceil(2);
    while chunk >= 1 {
        let mut from = 0;
        let mut cut = false;
        while from < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(from..(from + chunk).min(steps.len()));
            match replayed(notes, &fewer, entropy)? {
                (taken, Some((check, found)))
                    if class(check, &found) == key && taken.len() < steps.len() =>
                {
                    steps = taken;
                    cut = true;
                }
                _ => from += chunk,
            }
        }
        if !cut {
            chunk /= 2;
        }
    }
    Ok(steps)
}

/// A row of `reds/`'s `oracle` side.
enum Row {
    /// A class this tree fails, its `steps` reaching it: reported, not failed, and failed once its
    /// steps no longer reach it, its row stale. Only the integrator adds one; its owner's fix
    /// deletes it.
    Red {
        class: String,
        steps: Vec<Act>,
        entropy: u64,
        owner: String,
    },
    /// A defect the search reaches too rarely to guard (`cause` names the fix, or the plant,
    /// whose undoing makes `steps` reach `class`): its steps must hold on this tree.
    Planted {
        class: String,
        steps: Vec<Act>,
        entropy: u64,
        cause: String,
    },
    /// A fault its steps commit themselves (`cause` names it), which `class`'s check must see: they
    /// fail as `class` on every tree, or the check is blind. It excuses no seed.
    Caught {
        class: String,
        steps: Vec<Act>,
        entropy: u64,
        cause: String,
    },
}

impl Row {
    fn decode(row: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| row.get(key)?.as_str().map(str::to_owned);
        let steps = serde_json::from_value(row.get("steps")?.clone()).ok()?;
        let entropy = match row.get("entropy") {
            Some(entropy) => entropy.as_u64()?,
            None => 0,
        };
        match text("side")?.as_str() {
            "oracle" => Some(Self::Red {
                class: text("class")?,
                steps,
                entropy,
                owner: text("owner")?,
            }),
            "planted" => Some(Self::Planted {
                class: text("class")?,
                steps,
                entropy,
                cause: text("cause")?,
            }),
            "caught" => Some(Self::Caught {
                class: text("class")?,
                steps,
                entropy,
                cause: text("cause")?,
            }),
            _ => None,
        }
    }
}

/// The oracle's rows of `reds/`; `None` where one does not decode.
fn rows() -> Option<Vec<Row>> {
    let rows = serde_json::from_str::<serde_json::Value>(bench_trace::REDS).ok()?;
    rows.as_array()?
        .iter()
        .filter(|row| {
            matches!(
                row.get("side").and_then(serde_json::Value::as_str),
                Some("oracle" | "planted" | "caught")
            )
        })
        .map(Row::decode)
        .collect()
}

pub(super) fn run(notes: &Notes, args: &[String]) -> ExitCode {
    let ran = match args.first().map(String::as_str) {
        Some("replay") => args
            .get(1)
            .ok_or_else(|| "replay takes the steps".to_owned())
            .and_then(|steps| serde_json::from_str::<Vec<Act>>(steps).map_err(|e| e.to_string()))
            .and_then(|steps| {
                let entropy = args.get(2).map_or(Ok(0), |entropy| {
                    entropy
                        .parse()
                        .map_err(|_| format!("replay's entropy {entropy} is no number"))
                })?;
                replayed(notes, &steps, entropy)
            })
            .map(|(steps, failed)| {
                let steps = serde_json::to_string(&steps).unwrap_or_default();
                if let Some((check, found)) = failed {
                    println!("oracle: replayed {steps}: {check}: {found}");
                    return false;
                }
                println!("oracle: replayed {steps}: every check held");
                true
            }),
        Some(n) => {
            let n: u64 = n.parse().unwrap_or(300);
            let from: u64 = args.get(1).and_then(|seed| seed.parse().ok()).unwrap_or(1);
            searched(notes, from, n)
        }
        None => searched(notes, 1, 300),
    };
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("oracle: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Whether every planted tape of `rows` holds and every caught one fails as its class.
fn stood(notes: &Notes, rows: &[Row]) -> Result<bool, String> {
    let mut held = true;
    for row in rows {
        match row {
            Row::Red { .. } => {}
            Row::Planted {
                class,
                steps,
                entropy,
                cause,
            } => {
                if let (_, Some((check, found))) = replayed(notes, steps, *entropy)? {
                    held = false;
                    println!("planted {cause} ({class}) fails on this tree: {check}: {found}");
                }
            }
            Row::Caught {
                class: key,
                steps,
                entropy,
                cause,
            } => {
                let (_, failed) = replayed(notes, steps, *entropy)?;
                let found = failed.map(|(check, found)| class(check, &found));
                if found.as_ref() != Some(key) {
                    held = false;
                    let found = found.as_deref().unwrap_or("nothing");
                    println!("caught {cause} ({key}) is not seen: its tape fails as {found}");
                }
            }
        }
    }
    Ok(held)
}

/// The listed reds and the planted and caught tapes, then `n` histories from seeds `from..`: whether
/// every listed red still fails, every planted tape holds, every caught one is seen and every class
/// was listed.
fn searched(notes: &Notes, from: u64, n: u64) -> Result<bool, String> {
    let rows = rows().ok_or("packages/embedded/bench/oracle/reds/ does not decode")?;
    let listed: Vec<(&String, &Vec<Act>, u64, &String)> = rows
        .iter()
        .filter_map(|row| match row {
            Row::Red {
                class,
                steps,
                entropy,
                owner,
            } => Some((class, steps, *entropy, owner)),
            Row::Planted { .. } | Row::Caught { .. } => None,
        })
        .collect();
    let mut held = true;
    for &(key, steps, entropy, owner) in &listed {
        let (_, failed) = replayed(notes, steps, entropy)?;
        match failed.map(|(check, found)| class(check, &found)) {
            Some(found) if found == key.as_str() => {}
            Some(found) => {
                held = false;
                println!("class RED {key} (owner {owner}) now fails as {found}");
            }
            None => {
                held = false;
                println!(
                    "class RED {key} (owner {owner}) is no longer red: delete its row from bench/oracle/reds/"
                );
            }
        }
    }
    held &= stood(notes, &rows)?;
    let mut classes: Vec<(String, Vec<u64>)> = Vec::new();
    let mut steps_taken = 0;
    let mut reacted = Vec::new();
    for seed in from..from.saturating_add(n) {
        let (steps, failed) = drawn(notes, seed)?;
        steps_taken += steps.len();
        if steps
            .iter()
            .any(|step| matches!(step, Act::React { room: true, .. }))
        {
            reacted.push(seed.to_string());
        }
        let Some((check, found)) = failed else {
            continue;
        };
        let key = class(check, &found);
        if let Some((_, seeds)) = classes.iter_mut().find(|(held, _)| *held == key) {
            seeds.push(seed);
            continue;
        }
        classes.push((key.clone(), vec![seed]));
        if listed.iter().any(|(class, ..)| **class == key) {
            continue;
        }
        held = false;
        let shrunk = shrunk(notes, steps, &key, seed)?;
        println!(
            "oracle: seed {seed}: {check}: {found}\n  replay: {} {seed}",
            serde_json::to_string(&shrunk).unwrap_or_default()
        );
    }
    for (key, seeds) in &classes {
        let owner = listed
            .iter()
            .find(|(class, ..)| *class == key)
            .map(|(.., owner)| owner);
        let shown: Vec<String> = seeds.iter().take(12).map(u64::to_string).collect();
        println!(
            "class {key}: {} seed(s): {}{}",
            seeds.len(),
            shown.join(" "),
            owner.map_or_else(String::new, |owner| format!("; listed, owner {owner}"))
        );
    }
    println!(
        "oracle: room reactions drawn by seed(s): {}",
        reacted.join(" ")
    );
    println!(
        "oracle: {n} histories from seed {from}, {steps_taken} steps, {} failure class(es), {} listed",
        classes.len(),
        listed.len()
    );
    Ok(held)
}
