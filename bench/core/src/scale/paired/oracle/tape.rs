//! The oracle's driver: each history drawn in process from its own seed, a failure's class shrunk
//! to the fewest steps that still fail it, and a history replayed from its printed steps.
//!
//! `<n> <first seed>` draws `n` histories from seeds `first seed..` and shrinks the first history of
//! each failure class; `replay <steps> [<entropy>]` takes a printed history's steps (JSON) again,
//! its deployment drawing from `entropy` (0 when absent).
//!
//! The deployment's random draws (an epoch, a key's secret, a nonce, a mutation id) are a
//! history's input as its steps are: a drawn history's deployment draws from its seed, so one
//! history gives one verdict alone or after any other.

use std::process::ExitCode;

use super::{Act, Notes, SECOND, STEPS};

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

/// docs/spec/sync/peers.yaml, Carried
const PAIRED: u64 = 0x5041_4952_4544_5441;

/// One history drawn from `seed`, checked after every step; one in four seeds, drawn from the reset
/// tape, then resets its store (`Act::Rotate`, docs/spec/sync/reset.md), and one in two of the rest,
/// drawn from the paired tape, approves Alice's second device and has one of her two hand the other
/// a page it drafts out of the deployment's reach (docs/spec/sync/peers.yaml, Carried). Either then
/// takes up to `STEPS / 4` steps more and ends quiet, so every history the seed drew before stands
/// as its prefix.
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
    let mut tail = Tape(seed ^ RESET);
    let opening = if tail.next() % 4 == 0 {
        vec![Act::Rotate]
    } else {
        tail = Tape(seed ^ PAIRED);
        if tail.next() % 2 != 0 {
            return Ok((steps, None));
        }
        carrying(if tail.next() % 2 == 0 { 0 } else { SECOND })
    };
    let after = tail.next() % u64::from(STEPS / 4);
    let random = (0..after).map(|_| None);
    for fixed in opening
        .into_iter()
        .map(Some)
        .chain(random)
        .chain([Some(Act::Quiet)])
    {
        let choices = rooms.choices();
        let act = match fixed {
            Some(act) if choices.iter().any(|(offered, _)| *offered == act) => act,
            Some(_) => continue,
            None => {
                let weights: Vec<u32> = choices
                    .iter()
                    .map(|(act, weight)| plan.weight(last, act.kind(), *weight))
                    .collect();
                let Some((act, _)) = choices.into_iter().nth(tail.draw(&weights)) else {
                    break;
                };
                act
            }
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

/// docs/spec/sync/peers.yaml, Carried
fn carrying(at: usize) -> Vec<Act> {
    let other = SECOND - at;
    vec![
        Act::Quiet,
        Act::Approve { at: SECOND },
        Act::Quiet,
        Act::Refuse { at, refused: true },
        Act::Draft { at },
        Act::Serve { at },
        Act::Take { at: other },
        Act::Serve { at: other },
    ]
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

/// `n` histories from seeds `from..`: whether every one held.
fn searched(notes: &Notes, from: u64, n: u64) -> Result<bool, String> {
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
        let shrunk = shrunk(notes, steps, &key, seed)?;
        println!(
            "oracle: seed {seed}: {check}: {found}\n  replay: {} {seed}",
            serde_json::to_string(&shrunk).unwrap_or_default()
        );
    }
    for (key, seeds) in &classes {
        let shown: Vec<String> = seeds.iter().take(12).map(u64::to_string).collect();
        println!("class {key}: {} seed(s): {}", seeds.len(), shown.join(" "));
    }
    println!(
        "oracle: room reactions drawn by seed(s): {}",
        reacted.join(" ")
    );
    println!(
        "oracle: {n} histories from seed {from}, {steps_taken} steps, {} failure class(es)",
        classes.len()
    );
    Ok(classes.is_empty())
}
