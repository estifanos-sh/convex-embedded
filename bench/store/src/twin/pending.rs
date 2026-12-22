//! `bench-store twin pending`: what the driver's held state reads per status, landing and naming
//! as a field's tracked records and retired writers grow (docs/spec/principles.yaml, Cost).

use remote::held::{
    Admission, Adopt, Answer, Chunks, Delivery, Fields, Held, Status, Transition, Verdict, Version,
};
use sequence::Writer;
use storage::held::Field;

use super::{NAME, Out, PAGE, answer_each, pushed};

const NONE: Option<Status> = Some(Status {
    counter: i64::MIN,
    through: None,
});

/// The rows, each at `n` 100 and 1000: one operation's visits stay within 2x.
pub(super) fn rows() -> bool {
    [
        grows(
            "pending statuses",
            "status of a writer folding none of its tracked records",
            statuses,
        ),
        grows(
            "pending landings",
            "own started answer folding none of the tracked records",
            landings,
        ),
        grows(
            "pending naming",
            "status naming one of the retired writers being named, and the push it frees",
            naming,
        ),
        grows(
            "pending waits",
            "transition paging one field beside the waiting started answers",
            waits,
        ),
        grows(
            "pending statused",
            "status reaching a field whose started answer waits",
            statused,
        ),
        grows(
            "pending statused members",
            "status reaching a field whose started answer of n members waits",
            members,
        ),
        grows(
            "pending drained",
            "status of the own writer folding one more of its tracked records, landed beside the answer",
            drained,
        ),
        grows(
            "pending folded",
            "status of the own writer folding one more of its tracked records, in one transition",
            folded,
        ),
        grows(
            "pending adopted",
            "answer adopting the one record it ran alone, n earlier own records waiting below it",
            adopted,
        ),
    ]
    .into_iter()
    .all(|held| held)
}

fn grows(row: &str, unit: &str, run: fn(u64) -> Out<u64>) -> bool {
    let mut read = Vec::new();
    for n in [100_u64, 1000] {
        match run(n) {
            Ok(count) => {
                println!("{row}: n {n}: {count} visits over {n} of: {unit}");
                read.push(count / n);
            }
            Err(error) => {
                println!("{row}: RED n {n}: {error}");
                return false;
            }
        }
    }
    let [small, large] = read.as_slice() else {
        return false;
    };
    let held = *large <= 2 * small.max(&1);
    if !held {
        println!("{row}: RED the visits one operation costs grew more than 2x from 100 to 1000");
    }
    held
}

fn visits() -> u64 {
    remote::HELD_VISITED.load(std::sync::atomic::Ordering::Relaxed)
        + storage::held::OWNED.load(std::sync::atomic::Ordering::Relaxed)
}

/// A driver tracking `n` answered records of its own writer, none folded.
fn tracking(n: u64) -> Out<(Held, Fields, Writer)> {
    let current = Writer::replica("twin pending current");
    let field = pushed(&[(current, n)])?;
    let counters: Vec<i64> = field.recorded().map(|record| record.counter).collect();
    let mut driver = Held::new(current);
    driver.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    answer_each(&mut driver, &mut fields, &counters)?;
    if !driver.lags(NAME) {
        return Err("the answered records are not tracked".to_owned());
    }
    Ok((driver, fields, current))
}

const NAMELESS: Admission = Admission {
    ready: None,
    index: None,
    next: None,
    sealed: false,
};

fn statuses(n: u64) -> Out<u64> {
    let (mut driver, mut fields, current) = tracking(n)?;
    let before = visits();
    for at in 0..n {
        driver
            .land(
                &mut fields,
                Transition {
                    ts: 3 + at,
                    status: vec![(current, NAME.to_owned(), NONE, NAMELESS)],
                    ..Transition::default()
                },
            )
            .map_err(|error| format!("the status: {error}"))?;
    }
    let read = visits() - before;
    if !driver.lags(NAME) {
        return Err("a status folding none forgot a tracked record".to_owned());
    }
    Ok(read)
}

fn landings(n: u64) -> Out<u64> {
    let (mut driver, mut fields, current) = tracking(n)?;
    driver.heard = Some((current, 0));
    let before = visits();
    for at in 0..n {
        let chunks = chunks(current, NONE, Some(i64::MIN));
        driver
            .land(
                &mut fields,
                Transition {
                    ts: 3 + at,
                    chunks: vec![(NAME.to_owned(), chunks)],
                    ..Transition::default()
                },
            )
            .map_err(|error| format!("the landing: {error}"))?;
    }
    let read = visits() - before;
    if !driver.lags(NAME) {
        return Err("a landing folding none forgot a tracked record".to_owned());
    }
    Ok(read)
}

fn naming(n: u64) -> Out<u64> {
    let retired: Vec<Writer> = (0..n)
        .map(|at| Writer::replica(&format!("twin pending retired {at}")))
        .collect();
    let mut writers: Vec<(Writer, u64)> = retired.iter().map(|writer| (*writer, 1)).collect();
    let current = Writer::replica("twin pending current");
    writers.push((current, 1));
    let field: Field = pushed(&writers)?;
    let last = field
        .recorded()
        .map(|record| record.counter)
        .last()
        .ok_or_else(|| "no record".to_owned())?;
    let mut driver = Held::new(current);
    driver.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    if driver
        .named(&mut fields, NAME, last)
        .map_err(|error| format!("the naming: {error}"))?
        || !driver.naming(NAME)
    {
        return Err("the field names none of its retired writers".to_owned());
    }
    let before = visits();
    for (at, writer) in retired.iter().enumerate() {
        let index = u32::try_from(at).map_err(|error| error.to_string())? + 10;
        let admission = Admission {
            index: Some(index),
            ..NAMELESS
        };
        let ts = 3 + u64::try_from(at).map_err(|error| error.to_string())?;
        driver
            .land(
                &mut fields,
                Transition {
                    ts,
                    status: vec![(*writer, NAME.to_owned(), None, admission)],
                    ..Transition::default()
                },
            )
            .map_err(|error| format!("the status: {error}"))?;
        driver
            .named(&mut fields, NAME, last)
            .map_err(|error| format!("the push: {error}"))?;
    }
    let read = visits() - before;
    if driver.naming(NAME) {
        return Err("a retired writer stays unnamed".to_owned());
    }
    Ok(read)
}

/// Visits as `n` transitions each page one field while `n` other fields' started answers wait on a
/// retired writer: a transition stages and releases only what it moved (docs/spec/sync/reclaim.yaml,
/// Wait).
fn waits(n: u64) -> Out<u64> {
    let shared = Writer::replica("twin pending shared");
    let current = Writer::replica("twin pending current");
    let mut driver = Held::new(current);
    let mut fields = Fields::new();
    let mut started = Vec::new();
    let mut admitted = Vec::new();
    for at in 0..n {
        let name = format!("twin pending wait {at}");
        fields.insert(name.clone(), pushed(&[(shared, 1), (current, 1)])?);
        driver.hold(&name);
        started.push((
            name.clone(),
            chunks(Writer::replica("twin pending other"), None, None),
        ));
        admitted.push((shared, name, 1));
    }
    let admitted: Vec<(Writer, &str, u64)> = admitted
        .iter()
        .map(|(writer, name, ready)| (*writer, name.as_str(), *ready))
        .collect();
    driver
        .land(&mut fields, super::admitting(&admitted, started))
        .map_err(|error| format!("the started answers: {error}"))?;
    if driver.deferring().len() as u64 != n {
        return Err("a started answer does not wait".to_owned());
    }
    fields.insert(NAME.to_owned(), pushed(&[(current, 1)])?);
    driver.hold(NAME);
    let before = visits();
    for at in 0..n {
        driver
            .land(
                &mut fields,
                Transition {
                    ts: 3 + at,
                    pages: vec![(NAME.to_owned(), PAGE)],
                    ..Transition::default()
                },
            )
            .map_err(|error| format!("the page: {error}"))?;
    }
    let read = visits() - before;
    if driver.deferring().len() as u64 != n {
        return Err("a started answer stopped waiting".to_owned());
    }
    Ok(read)
}

/// Visits as `n` transitions each bring a status to the one field whose started answer waits on a
/// retired writer: a transition stages only the statuses it queues, never the field's queue
/// (docs/spec/sync/peers.yaml, Released).
fn statused(n: u64) -> Out<u64> {
    waiting(n, 0)
}

/// As [`statused`], the waiting answer naming `n` members: a status shares the answer and reads
/// none of its members again (docs/spec/sync/reclaim.yaml, Wait).
fn members(n: u64) -> Out<u64> {
    waiting(n, n)
}

/// Visits as one transition lands the field's started answer beside `n` statuses of its own
/// writer, each folding one more of its `n` tracked records: the landing folds each writer once,
/// through its highest cutoff (docs/spec/sync/peers.yaml, Released; docs/spec/sync/link.yaml,
/// Folded).
fn drained(n: u64) -> Out<u64> {
    rising(n, true)
}

/// As [`drained`], the `n` statuses landing in one transition with no answer beside them: the
/// transition folds each writer once, through its highest cutoff (docs/spec/sync/link.yaml,
/// Folded).
fn folded(n: u64) -> Out<u64> {
    rising(n, false)
}

fn rising(n: u64, answered: bool) -> Out<u64> {
    let (mut driver, mut fields, current) = tracking(n)?;
    let status = fields
        .get(NAME)
        .ok_or_else(|| "no field".to_owned())?
        .recorded()
        .map(|record| {
            let cutoff = Status {
                counter: record.counter.saturating_add(1),
                through: None,
            };
            (current, NAME.to_owned(), Some(cutoff), NAMELESS)
        })
        .collect();
    let before = visits();
    driver
        .land(
            &mut fields,
            Transition {
                ts: 1000,
                chunks: if answered {
                    vec![(
                        NAME.to_owned(),
                        chunks(Writer::replica("twin pending other"), None, None),
                    )]
                } else {
                    Vec::new()
                },
                status,
                ..Transition::default()
            },
        )
        .map_err(|error| format!("the answer: {error}"))?;
    let read = visits() - before;
    if answered && driver.lags(NAME) {
        return Err("the statuses left a tracked record unfolded".to_owned());
    }
    Ok(read)
}

/// Visits as each of `n` own records is called and answered with an adoption of it alone while
/// `n` earlier own records answered without one still wait below it: each answer reads what it
/// names and one record past, never the waiting records, and refuses (docs/spec/sync/driver.yaml,
/// Adopted; docs/spec/principles.yaml, Cost).
fn adopted(n: u64) -> Out<u64> {
    let current = Writer::replica("twin pending current");
    let field = pushed(&[(current, 2 * n)])?;
    let counters: Vec<i64> = field.recorded().map(|record| record.counter).collect();
    let (waiting, adopting) = counters.split_at(counters.len() / 2);
    let mut driver = Held::new(current);
    driver.hold(NAME);
    let mut fields = Fields::new();
    fields.insert(NAME.to_owned(), field);
    let control = Version {
        counter: 1,
        nonce: 1,
    };
    let started = Chunks::Started {
        control,
        seed: 1,
        seeded: None,
        page: PAGE,
        writer: current,
        own: Some(0),
        members: Vec::new(),
        status: None,
        folded: None,
        landing: Delivery::Folds(Vec::new()),
    };
    driver
        .land(
            &mut fields,
            Transition {
                ts: 1,
                chunks: vec![(NAME.to_owned(), started)],
                ..Transition::default()
            },
        )
        .map_err(|error| format!("the started answer: {error}"))?;
    answer_each(&mut driver, &mut fields, waiting)?;
    let mut cursor = None;
    let before = visits();
    for counter in adopting {
        driver
            .minted(&mut fields, NAME, *counter, &mut cursor)
            .map_err(|error| format!("the mint: {error}"))?;
        driver
            .fly(&mut fields, &[(NAME.to_owned(), *counter)], false)
            .map_err(|error| format!("the call: {error}"))?;
        let adopt = Adopt {
            from: Some(control),
            digest: 1,
            writer: current,
            index: 0,
            through: *counter,
            records: 1,
            next: 0,
            entries: Vec::new(),
            row: PAGE,
        };
        let adopted = Version {
            counter: 2,
            nonce: 2,
        };
        driver
            .answer(
                &mut fields,
                Answer::Ran {
                    ts: 2,
                    verdicts: vec![Verdict::Applied],
                    chunks: Vec::new(),
                    adopted: vec![(NAME.to_owned(), adopted, adopt)],
                },
            )
            .map_err(|error| format!("the answer: {error}"))?;
    }
    let read = visits() - before;
    if !driver.lags(NAME) {
        return Err("an adoption naming one record took the records waiting below it".to_owned());
    }
    Ok(read)
}

/// Visits from the first queued status through the release that drains the queue.
fn waiting(n: u64, named: u64) -> Out<u64> {
    let shared = Writer::replica("twin pending shared");
    let current = Writer::replica("twin pending current");
    let other = Writer::replica("twin pending other");
    let mut driver = Held::new(current);
    let mut fields = Fields::new();
    let field = pushed(&[(shared, 1), (current, 1)])?;
    let retired: Vec<i64> = field
        .recorded()
        .filter(|record| field.owners().of(record.counter).is_some())
        .map(|record| record.counter)
        .collect();
    fields.insert(NAME.to_owned(), field);
    driver.hold(NAME);
    let mut answer = chunks(other, None, None);
    if let Chunks::Started { members, .. } = &mut answer {
        members.extend((0..named).map(|at| remote::held::Named {
            writer: value::Hex::encode(&Writer::replica(&format!("twin pending member {at}")).0),
            status: None,
            admission: NAMELESS,
            folded: None,
        }));
    }
    driver
        .land(
            &mut fields,
            super::admitting(&[(shared, NAME, 1)], vec![(NAME.to_owned(), answer)]),
        )
        .map_err(|error| format!("the started answer: {error}"))?;
    if driver.deferring().len() != 1 {
        return Err("the started answer does not wait".to_owned());
    }
    let before = visits();
    for ts in (0..n).map(|at| at + 3) {
        driver
            .land(
                &mut fields,
                Transition {
                    ts,
                    status: vec![(other, NAME.to_owned(), NONE, NAMELESS)],
                    ..Transition::default()
                },
            )
            .map_err(|error| format!("the status: {error}"))?;
    }
    if driver.deferring().len() != 1 {
        return Err("the started answer stopped waiting".to_owned());
    }
    answer_each(&mut driver, &mut fields, &retired)?;
    let read = visits() - before;
    if !driver.deferring().is_empty() {
        return Err("the started answer still waits with its record answered".to_owned());
    }
    Ok(read)
}

fn chunks(writer: Writer, status: Option<Status>, folded: Option<i64>) -> Chunks {
    Chunks::Started {
        control: Version {
            counter: 1,
            nonce: 1,
        },
        seed: 1,
        seeded: None,
        page: PAGE,
        writer,
        own: None,
        members: Vec::new(),
        status,
        folded,
        landing: Delivery::Folds(Vec::new()),
    }
}
