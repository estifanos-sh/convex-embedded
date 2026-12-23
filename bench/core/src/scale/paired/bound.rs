//! A device's plain mutation naming rows by the lineages its device files them under, which its
//! argument binding names by their hosted ids.

use std::path::Path;

use binding::CallKind;
use value::Value;

use super::audiences::{opened, vaults};
use super::forged::sealed;
use super::object;

pub(super) const BOUND: &str = "a device's plain mutation naming a row and a field's row by the lineages the device files them under sends neither lineage, its argument binding naming each by its hosted id, so the deployment patches that row and stores the hosted id the field names";

/// What went wrong of [`BOUND`]: Alice's device patches memo 0, of vault 7, by `raw:spread` naming
/// the memo and vault 8 by the lineages it files them under (docs/spec/storage/ids.md, Bound).
fn bound((pack, program, dir): (&str, &str, &Path)) -> Result<Vec<String>, String> {
    let (mut world, pay) = opened(pack, program, &dir.join("bound"))?;
    let vaults = vaults(&mut world, &pay, (2, 1), "bound")?;
    let [seven, eight] = vaults.as_slice() else {
        return Err(format!("alice holds {} vaults", vaults.len()));
    };
    let memo = sealed(&mut world, seven, (0.0, "seven"))?;
    let named = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["_id"] == eight.as_str())
        .and_then(|row| row["embedded"]["lineage"].as_str().map(str::to_owned))
        .ok_or("vault 8 stores no lineage")?;
    let mut wrong = Vec::new();
    for lineage in [&memo, &named] {
        if value::Minted::decode(lineage).is_none() {
            wrong.push(format!(
                "{lineage} is no minted lineage, so the row proves nothing"
            ));
        }
    }
    world.socket.heard = Some(Vec::new());
    let answered = world.call(
        0,
        CallKind::Mutation,
        "raw:spread",
        &object(&[
            ("memo", Value::String(memo.clone())),
            ("row", object(&[("vault", Value::String(named.clone()))])),
        ]),
    );
    world.settle()?;
    if let Err(error) = answered {
        wrong.push(format!("the plain patch failed: {error}"));
    }
    for frame in world.socket.heard.take().unwrap_or_default() {
        if frame.contains("raw:spread") && (frame.contains(&memo) || frame.contains(&named)) {
            wrong.push(format!(
                "the plain patch sent a lineage: {}",
                frame.chars().take(300).collect::<String>()
            ));
        }
    }
    let stored = world
        .socket
        .rows("memos")?
        .into_iter()
        .find(|row| row["n"] == 0.0)
        .map(|row| row["vault"].clone());
    if stored.as_ref().and_then(serde_json::Value::as_str) != Some(eight.as_str()) {
        wrong.push(format!(
            "memo 0 stores vault {stored:?}, not vault 8's hosted id {eight}"
        ));
    }
    world.socket.close();
    Ok(wrong)
}

/// [`bound`], gated as [`BOUND`]: each of what went wrong one red.
pub(super) fn bindings(at: (&str, &str, &Path)) -> bool {
    let wrong = bound(at).unwrap_or_else(|error| vec![error]);
    for wrong in &wrong {
        eprintln!("bound: {wrong}");
    }
    bench_trace::exact(
        "",
        BOUND,
        "checks",
        u64::try_from(wrong.len()).unwrap_or(u64::MAX),
        0,
    )
}
