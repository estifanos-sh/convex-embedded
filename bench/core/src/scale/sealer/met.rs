//! The `sealer` row's values naming a generation the held log lacks, each met by a reader that
//! has read the audience whole (docs/spec/sync/keys.yaml, Sender): online one loads until a read
//! of the log asked after it was met answers, is then forged, and opens with the landing of the
//! log that holds the generation; offline it is unheld and asks nothing.

use super::opened::{Ended, Fault, Opened, Ordered, Prepared, prepared};
use super::{FIELD, TABLE};

/// Where an envelope names its generation, and its nonce past its sender's handle.
const GENERATION: usize = 1;
const NONCE: usize = 2 + seal::HANDLE;

/// `envelope` naming a generation no log holds, `at` in its nonce so each is another value.
fn unordered(envelope: &[u8], at: usize) -> Vec<u8> {
    let mut named = envelope.to_vec();
    named[GENERATION] = 9;
    named[NONCE..NONCE + 8].copy_from_slice(&(at as u64).to_be_bytes());
    named
}

/// The reads standing that ask the log past the tip for a value.
fn past(prepared: &mut Prepared) -> u64 {
    prepared
        .device
        .reads()
        .keys()
        .filter(|key| key.starts_with("past:"))
        .count() as u64
}

fn shown(prepared: &mut Prepared, envelope: &[u8], online: bool) -> String {
    let device = &mut prepared.device;
    let answer = if online {
        device.open_online((TABLE, "named"), FIELD, envelope)
    } else {
        device.open((TABLE, "named"), FIELD, envelope)
    };
    answer.map_or_else(|error| error, |_| "opened".to_owned())
}

/// The reader of a ten-member audience, once it has opened a value of its first generation.
fn reader() -> Result<Prepared, String> {
    let mut prepared = prepared(10, None)?;
    match prepared.drive() {
        Ended::Opened(_) => Ok(prepared),
        Ended::Refused(error) | Ended::Stalled(error) => Err(error),
    }
}

/// Every new read of the device answered once.
fn turn(prepared: &mut Prepared) -> u64 {
    let asked = prepared.device.reads();
    let (fresh, answers) = prepared.asked(asked, &mut Opened::default());
    prepared.device.answer(answers);
    fresh
}

fn gated(lines: &mut Vec<String>, item: &str, seen: &[String], wanted: &[&str]) -> bool {
    let wrong = seen
        .iter()
        .zip(wanted)
        .filter(|(seen, wanted)| seen != wanted)
        .count() as u64
        + seen.len().abs_diff(wanted.len()) as u64;
    lines.push(format!("{item}: {seen:?}, for {wanted:?}"));
    lines.push(super::super::gate(
        item,
        "read",
        "answers wrong",
        (1, 1),
        (wrong, wrong),
        "= 0",
        wrong == 0,
    ));
    wrong == 0
}

/// Two values, the second met while the first's read is in flight.
fn staled(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut prepared = reader()?;
    let [first, second] = [1, 2].map(|at| unordered(&prepared.envelope, at));
    let mut seen = vec![shown(&mut prepared, &first, true)];
    let asked = prepared.device.reads();
    seen.push(shown(&mut prepared, &second, true));
    let (_, answers) = prepared.asked(asked, &mut Opened::default());
    prepared.device.answer(answers);
    for value in [&first, &second] {
        seen.push(shown(&mut prepared, value, true));
    }
    turn(&mut prepared);
    seen.push(shown(&mut prepared, &second, true));
    seen.push(format!("{} asked", past(&mut prepared)));
    Ok(gated(
        lines,
        "sealer: a value naming a generation the log lacks, met while a read of the log is in flight, waits for the next",
        &seen,
        &[
            "loading", "loading", "forged", "loading", "forged", "0 asked",
        ],
    ))
}

/// A value met offline, then online.
fn offline(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut prepared = reader()?;
    let value = unordered(&prepared.envelope, 1);
    let mut seen = vec![shown(&mut prepared, &value, false)];
    seen.push(format!("{} asked", past(&mut prepared)));
    seen.push(shown(&mut prepared, &value, true));
    seen.push(format!("{} asked", past(&mut prepared)));
    seen.push(shown(&mut prepared, &value, false));
    Ok(gated(
        lines,
        "sealer: a value naming a generation the log lacks is unheld offline and asks nothing, and asks the log online",
        &seen,
        &[
            "pending generation",
            "0 asked",
            "loading",
            "1 asked",
            "pending generation",
        ],
    ))
}

/// When the deployment orders the `Key` a value is sealed under.
#[derive(Clone, Copy)]
enum Landed {
    /// While the read past the tip is in flight.
    Asked,
    /// Once that read answered without it.
    Forged,
    /// The same, the value's sender record landing beside it, as a link carries both.
    Beside,
}

/// A value under a `Key` its reader's log lacks: what it answers before the landing, every answer
/// but a load between that and the last, the last, and the reads of the log then standing.
fn landed(lines: &mut Vec<String>, landing: Landed) -> Result<bool, String> {
    let mut prepared = prepared(10, Some(Fault::Rekeyed(Ordered::Before)))?;
    let mut value = prepared.envelope.clone();
    let mut before = shown(&mut prepared, &value, true);
    while turn(&mut prepared) > 0 {
        before = shown(&mut prepared, &value, true);
    }
    if matches!(landing, Landed::Asked) {
        // another value of that generation, which no key opens
        value[NONCE] ^= 1;
        before = shown(&mut prepared, &value, true);
    }
    let mut seen = vec![before];
    prepared.paged.fault = Some(Fault::Rekeyed(Ordered::After));
    seen.push(format!("{} changed", prepared.changed()));
    if matches!(landing, Landed::Beside) {
        while turn(&mut prepared) > 0 {}
        prepared.recorded()?;
    }
    let mut last = shown(&mut prepared, &value, true);
    let mut between = Vec::new();
    let mut turns = 0;
    while turn(&mut prepared) > 0 {
        turns += 1;
        between.push(std::mem::replace(
            &mut last,
            shown(&mut prepared, &value, true),
        ));
    }
    between.retain(|answer| answer != "loading" && *answer != last);
    seen.push(format!("{between:?} between"));
    seen.push(last);
    seen.push(format!("{} asked", past(&mut prepared)));
    if matches!(landing, Landed::Beside) {
        seen.push(format!("{turns} turns"));
    }
    let (item, wanted): (_, &[&str]) = match landing {
        Landed::Asked => (
            "sealer: a value whose generation lands while its read is in flight is never forged",
            &[
                "loading",
                "1 changed",
                "[] between",
                "pending sender record",
                "0 asked",
            ],
        ),
        Landed::Forged => (
            "sealer: a value read forged loads, then opens, once the log that holds its generation lands and its record is read",
            &["forged", "1 changed", "[] between", "opened", "0 asked"],
        ),
        Landed::Beside => (
            "sealer: a value read forged opens once the log that holds its generation lands beside its record, nothing more asked",
            &[
                "forged",
                "1 changed",
                "[] between",
                "opened",
                "0 asked",
                "0 turns",
            ],
        ),
    };
    Ok(gated(lines, item, &seen, wanted))
}

/// How a reader the `Key` leaves out holds its wrap of the `Key` before.
#[derive(Clone, Copy)]
enum Left {
    /// Opened, its read answered long before.
    Opened,
    /// Answered in the delivery that lands the `Key`.
    Beside,
}

/// A value under a `Key` its reader has no wrap of, the deployment answering its wrap of the `Key`
/// before.
fn left(lines: &mut Vec<String>, left: Left) -> Result<bool, String> {
    let mut prepared = prepared(10, Some(Fault::Rekeyed(Ordered::Before)))?;
    prepared.unshared();
    let value = prepared.envelope.clone();
    shown(&mut prepared, &value, true);
    let mut seen = match left {
        Left::Opened => {
            while turn(&mut prepared) > 0 {}
            Vec::new()
        }
        Left::Beside => {
            while prepared.unwrapped()? > 0 {}
            vec![shown(&mut prepared, &value, true)]
        }
    };
    prepared.paged.fault = Some(Fault::Rekeyed(Ordered::After));
    seen.push(format!("{} changed", prepared.changed()));
    while turn(&mut prepared) > 0 {}
    seen.push(shown(&mut prepared, &value, true));
    let (item, wanted): (_, &[&str]) = match left {
        Left::Opened => (
            "sealer: a value under a `Key` that left its reader out is unheld once the deployment answers its wrap again",
            &["1 changed", "pending wrap"],
        ),
        Left::Beside => (
            "sealer: a value under a `Key` that left its reader out is unheld where its wrap of the `Key` before arrives in the same delivery",
            &["loading", "2 changed", "pending wrap"],
        ),
    };
    Ok(gated(lines, item, &seen, wanted))
}

/// `n` values naming generations the log lacks, met together: the reads that stand and that are
/// asked until each has ended.
fn many(n: usize) -> Result<[u64; 3], String> {
    let mut prepared = reader()?;
    let values: Vec<Vec<u8>> = (0..n).map(|at| unordered(&prepared.envelope, at)).collect();
    let answered = |prepared: &mut Prepared| {
        values
            .iter()
            .filter(|value| shown(prepared, value, true) == "forged")
            .count() as u64
    };
    answered(&mut prepared);
    let standing = past(&mut prepared);
    let mut asked = 0;
    while past(&mut prepared) > 0 && asked < 8 {
        asked += past(&mut prepared);
        turn(&mut prepared);
    }
    Ok([standing, asked, answered(&mut prepared)])
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let staled = staled(lines)?;
    let offline = offline(lines)?;
    let mut landings = true;
    for landing in [Landed::Asked, Landed::Forged, Landed::Beside] {
        landings &= landed(lines, landing)?;
    }
    let left = left(lines, Left::Opened)? & left(lines, Left::Beside)?;
    let (few, large) = (many(10)?, many(1000)?);
    let within = few == [1, 2, 10] && large == [1, 2, 1000];
    lines.push(format!(
        "sealer: 10 and 1,000 values naming a generation the log lacks: [standing, asked, forged] {few:?} and {large:?}"
    ));
    lines.push(super::super::gate(
        "sealer: n values naming a generation the log lacks, met together",
        "read",
        "reads asked, one at a time",
        (10, 1000),
        (few[1], large[1]),
        "= 2",
        within,
    ));
    Ok(staled && offline && landings && left && within)
}
