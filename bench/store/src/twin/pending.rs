//! `bench-store twin pending`: what the driver's held state reads per status, landing and naming
//! as a field's tracked records and retired writers grow (docs/spec/principles.yaml, Cost).

use remote::held::{Admission, Chunks, Delivery, Fields, Held, Status, Transition, Version};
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
            "status naming one of the retired writers being named",
            naming,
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
        let chunks = Chunks::Started {
            control: Version {
                counter: 1,
                nonce: 1,
            },
            seed: 1,
            seeded: None,
            page: PAGE,
            writer: current,
            own: None,
            members: Vec::new(),
            status: NONE,
            folded: Some(i64::MIN),
            landing: Delivery::Folds(Vec::new()),
        };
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
    }
    let read = visits() - before;
    if driver.naming(NAME) {
        return Err("a retired writer stays unnamed".to_owned());
    }
    Ok(read)
}
