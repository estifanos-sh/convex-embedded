//! D21 (docs/spec/runtime/limits/transactions.yaml, Carried).

use std::path::Path;

use binding::CallKind;
use value::{Limits, Object, Value};

use super::device::Driven;

const WIDE: &str = "nests:wide";

fn refused(driven: &mut Driven, bytes: usize) -> Result<bool, String> {
    let mut args = Object::new();
    #[expect(clippy::cast_precision_loss, reason = "a size under 2^53 bytes")]
    args.insert("bytes", Value::Float64(bytes as f64));
    match driven.call(CallKind::Mutation, WIDE, &Value::Object(args)) {
        Ok(_) => Ok(false),
        Err(error) if error.contains("Arguments for nests:carry are too large") => {
            println!("carried: {bytes} bytes refused: {error}");
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

/// Whether a call of a few bytes is refused after its sibling's oversized arguments were.
fn poisoned(driven: &mut Driven, bytes: usize) -> Result<bool, String> {
    let mut args = Object::new();
    #[expect(clippy::cast_precision_loss, reason = "a size under 2^53 bytes")]
    args.insert("bytes", Value::Float64(bytes as f64));
    let refused = driven
        .call(CallKind::Mutation, "nests:poisoned", &Value::Object(args))?
        .ok_or_else(|| "nests:poisoned did not settle".to_owned())?;
    if let Value::String(refusal) = &refused {
        println!("carried: a small call after {bytes} bytes refused: {refusal}");
    }
    Ok(refused != Value::Null)
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut driven = Driven::open(pack, &dir.join("carried"))?;
    let (under, over) = (
        Limits::FUNCTION_ARGUMENT_BYTES - (1 << 20),
        Limits::FUNCTION_ARGUMENT_BYTES + (1 << 10),
    );
    let wrong = [
        u64::from(refused(&mut driven, under)?),
        u64::from(!refused(&mut driven, over)?),
        u64::from(poisoned(&mut driven, over)?),
    ];
    let pass = wrong == [0, 0, 0];
    println!(
        "{}",
        super::gate(
            "D21",
            "nested call arguments",
            "wrong verdicts on a nested call's arguments",
            (under as u64, over as u64),
            (wrong[0], wrong[1]),
            "= 0",
            wrong[..2] == [0, 0],
        )
    );
    println!(
        "{}",
        super::gate(
            "D21",
            "nested call arguments",
            "calls refused after a sibling's refusal",
            (over as u64, over as u64),
            (wrong[2], wrong[2]),
            "= 0",
            wrong[2] == 0,
        )
    );
    Ok(pass)
}
