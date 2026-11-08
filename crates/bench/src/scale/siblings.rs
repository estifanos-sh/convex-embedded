//! D20 (docs/spec/mutations/nested.yaml, Serial).

use std::path::Path;

use binding::CallKind;
use value::{Object, Value};

use super::device::Driven;

const TOGETHER: &str = "nests:together";
const DRAWN: &str = "nests:drawn";
const PENDING: &str = "nests:pending";
const OVERFLOW: &str = "nests:overflow";

fn answer(driven: &mut Driven, name: &str, args: Object) -> Result<Value, String> {
    driven
        .call(CallKind::Mutation, name, &Value::Object(args))?
        .ok_or_else(|| format!("{name} did not settle"))
}

/// On a core of its own, so each run draws from the same seed (docs/spec/mutations/nested.yaml, Random).
fn drawn(pack: &str, dir: &Path, calls: u32, serial: bool) -> Result<Vec<Value>, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("drawn-{calls}-{serial}")))?;
    let mut args = Object::new();
    args.insert("calls", Value::Float64(f64::from(calls)));
    args.insert("serial", Value::Boolean(serial));
    let run = answer(&mut driven, DRAWN, args)?;
    let mut draws = Vec::new();
    for key in ["nested", "caller"] {
        let made = run.get(key).and_then(Value::as_array).unwrap_or_default();
        if made.len() != calls as usize {
            return Err(format!("{DRAWN} answered {run:?}"));
        }
        draws.extend_from_slice(made);
    }
    Ok(draws)
}

fn mismatched(pack: &str, dir: &Path, calls: u32) -> Result<u64, String> {
    let (serial, spread) = (
        drawn(pack, dir, calls, true)?,
        drawn(pack, dir, calls, false)?,
    );
    Ok(serial.iter().zip(&spread).filter(|(a, b)| a != b).count() as u64)
}

/// docs/spec/mutations/nested.yaml, Rollback
fn taken(pack: &str, dir: &Path, calls: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("pending-{calls}")))?;
    let mut args = Object::new();
    args.insert("run", Value::String("pending".to_owned()));
    args.insert("calls", Value::Float64(f64::from(calls)));
    let run = answer(&mut driven, PENDING, args)?;
    let landed = listed(run.as_array().unwrap_or_default());
    let kept: Vec<(u64, String)> = (calls..2 * calls)
        .map(|n| (u64::from(n), "caller".to_owned()))
        .collect();
    println!(
        "siblings: {calls} calls pending kept {} of the caller's rows",
        landed.len()
    );
    Ok((landed.iter().filter(|row| !kept.contains(row)).count()
        + kept.iter().filter(|row| !landed.contains(row)).count()) as u64)
}

/// docs/spec/mutations/nested.yaml, Rollback
fn overflowed(pack: &str, dir: &Path) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join("overflow"))?;
    let mut args = Object::new();
    args.insert("run", Value::String("overflow".to_owned()));
    args.insert("rows", Value::Float64(12.0));
    args.insert("size", Value::Float64(800_000.0));
    let run = answer(&mut driven, OVERFLOW, args)?;
    let Value::String(refused) = run else {
        return Err(format!("{OVERFLOW} was not refused: {run:?}"));
    };
    let mut args = Object::new();
    args.insert("run", Value::String("overflow".to_owned()));
    let Value::Float64(kept) = answer(&mut driven, "nests:size", args)? else {
        return Err("nests:size did not answer a count".to_owned());
    };
    println!("siblings: an overflowing call refused ({refused}) left {kept} rows");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a count of rows"
    )]
    Ok(kept as u64)
}

fn together(driven: &mut Driven, run: &str, calls: u32, serial: bool) -> Result<Value, String> {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    args.insert("calls", Value::Float64(f64::from(calls)));
    args.insert("serial", Value::Boolean(serial));
    driven
        .call(CallKind::Mutation, TOGETHER, &Value::Object(args))?
        .ok_or_else(|| format!("{TOGETHER} did not settle"))
}

fn answered(n: u32) -> Value {
    match n % 3 {
        0 => Value::Float64(f64::from(n)),
        1 => {
            let mut thrown = Object::new();
            thrown.insert("thrown", Value::String(format!("thrown {n}")));
            Value::Object(thrown)
        }
        _ => Value::String(format!("row {n}")),
    }
}

fn rows(run: &Value) -> Vec<(u64, String)> {
    listed(
        run.get("rows")
            .and_then(Value::as_array)
            .unwrap_or_default(),
    )
}

fn listed(rows: &[Value]) -> Vec<(u64, String)> {
    let mut rows: Vec<(u64, String)> = rows
        .iter()
        .filter_map(|row| {
            let Some(Value::Float64(n)) = row.get("n") else {
                return None;
            };
            let body = row.get("body").and_then(Value::as_str)?;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a row's `n` is a call's ordinal"
            )]
            Some((*n as u64, body.to_owned()))
        })
        .collect();
    rows.sort();
    rows
}

fn wrong(pack: &str, dir: &Path, calls: u32) -> Result<[u64; 3], String> {
    let mut driven = Driven::open(pack, &dir.join(format!("siblings-{calls}")))?;
    let serial = together(&mut driven, "serial", calls, true)?;
    let wanted: Vec<Value> = (0..calls).map(answered).collect();
    let kept: Vec<(u64, String)> = (0..calls)
        .filter(|n| n % 3 != 1)
        .map(|n| {
            let body = if n % 3 == 0 { "counted" } else { "named" };
            (u64::from(n), body.to_owned())
        })
        .collect();
    if serial.get("answers").and_then(Value::as_array) != Some(&wanted[..]) || rows(&serial) != kept
    {
        return Err(format!("{TOGETHER} one call at a time answered {serial:?}"));
    }
    let spread = match together(&mut driven, "spread", calls, false) {
        Ok(spread) => spread,
        Err(error) => {
            println!("siblings: {calls} calls together threw: {error}");
            let calls = u64::from(calls);
            return Ok([calls, calls, calls]);
        }
    };
    let answers = spread
        .get("answers")
        .and_then(Value::as_array)
        .unwrap_or_default();
    let validators = (0..wanted.len())
        .filter(|&at| answers.get(at) != wanted.get(at))
        .count();
    let landed = rows(&spread);
    let rollbacks = landed.iter().filter(|row| !kept.contains(row)).count()
        + kept.iter().filter(|row| !landed.contains(row)).count();
    let spent = |run: &Value| match run.get("spent") {
        Some(Value::Object(spent)) => spent
            .iter()
            .map(|(metric, used)| (metric.to_owned(), used.clone()))
            .collect(),
        _ => Vec::new(),
    };
    let (alone, spread_spent) = (spent(&serial), spent(&spread));
    let marks = alone
        .iter()
        .filter(|metric| !spread_spent.contains(metric))
        .count();
    let written = |spent: &[(String, Value)]| {
        spent
            .iter()
            .filter(|(metric, _)| metric == "documentsWritten" || metric == "bytesWritten")
            .map(|(metric, used)| match used {
                Value::Float64(used) => format!("{metric} {used}"),
                _ => format!("{metric} ?"),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "siblings: {calls} calls together kept {} rows of {}, spent {}; one at a time spent {}",
        landed.len(),
        kept.len(),
        written(&spread_spent),
        written(&alone)
    );
    Ok([validators, rollbacks, marks].map(|count| count as u64))
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    let calls = 3;
    let [small, large] = [wrong(pack, dir, calls)?, wrong(pack, dir, 10 * calls)?];
    let mut pass = super::none(
        "D20",
        "sibling nested calls",
        "draws unlike the calls each awaited first",
        u64::from(calls),
        mismatched(pack, dir, calls)?,
        mismatched(pack, dir, 10 * calls)?,
    );
    pass &= super::none(
        "D20",
        "sibling nested calls",
        "caller rows a pending call's rollback took",
        u64::from(calls),
        taken(pack, dir, calls)?,
        taken(pack, dir, 10 * calls)?,
    );
    let left = overflowed(pack, dir)?;
    pass &= left == 0;
    println!(
        "{}",
        super::gate(
            "D20",
            "sibling nested calls",
            "rows a call refused as it returned left",
            (12, 12),
            (left, left),
            "= 0",
            left == 0,
        )
    );
    for (at, unit) in [
        "answers a sibling's return validator checked",
        "rows a rollback left or took wrongly",
        "metrics spent unlike the calls made one at a time",
    ]
    .into_iter()
    .enumerate()
    {
        pass &= super::none(
            "D20",
            "sibling nested calls",
            unit,
            u64::from(calls),
            small[at],
            large[at],
        );
    }
    Ok(pass)
}
