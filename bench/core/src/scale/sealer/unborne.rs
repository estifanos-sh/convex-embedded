//! The `sealer` row's uncarried root: a device owing its own membership of an audience row the
//! deployment holds unrooted, where neither the row nor the membership is an insert it has not
//! yet pushed, signs no root, for a root rides only with the record that inserts its carrier, and
//! a seal to the row is refused, never left waiting (docs/spec/sync/keys.yaml, Borne).

use std::path::Path;

use seal::Entropy;
use storage::KeyringsHeld;
use value::Value;

use super::{Account, FIELD, MEMBERS, TABLE, fail, members_store};
use kernel::Sealing;

/// The deployment's answer to each row find `device` asks: no root.
fn unrooted(device: &Sealing) -> Vec<remote::KeyringAnswer> {
    device
        .reads()
        .into_keys()
        .filter(|key| key.starts_with("find:"))
        .map(|key| remote::KeyringAnswer::Read {
            key,
            result: Ok(Value::Array(Vec::new())),
        })
        .collect()
}

/// The root appends the device signed with no carrier, and whether a seal to the row went
/// unrefused.
fn uncarried(dir: &Path) -> Result<(u64, u64), String> {
    let row = super::super::store::numbered_id(209, 0);
    let member = super::super::store::numbered_id(210, 0);
    let mut entropy = Entropy::new([97; 32]);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    let store =
        members_store(dir, &row, &[(&member, "alice")]).map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.found(&[alice.root().map_err(fail)?]);
    device.owe((TABLE, &row), "alice", (MEMBERS, &member), false);
    device.advance(&store)?;
    device.answer(unrooted(&device));
    device.advance(&store)?;
    let appends = device.appends();
    let sent = u64::try_from(
        appends
            .iter()
            .filter(|append| append.carried.is_none() && append.args.get("entries").is_some())
            .count(),
    )
    .unwrap_or(u64::MAX);
    let mut sealed = device.seal_online((TABLE, &row), FIELD, &Value::Null.encode());
    if sealed.as_ref().is_err_and(|error| error == "loading") {
        device.answer(unrooted(&device));
        device.advance(&store)?;
        sealed = device.seal_online((TABLE, &row), FIELD, &Value::Null.encode());
    }
    let refused = sealed.is_err_and(|error| error != "loading");
    Ok((sent, u64::from(!refused)))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let (sent, unrefused) = uncarried(&dir)?;
    let item = "sealer: a root owed for a membership of a row the deployment holds unrooted";
    for (gate, unit, count) in [
        ("uncarried", "root appends", sent),
        ("unrefused", "seals", unrefused),
    ] {
        lines.push(super::super::gate(
            item,
            gate,
            unit,
            (1, 1),
            (count, count),
            "= 0",
            count == 0,
        ));
    }
    Ok(sent == 0 && unrefused == 0)
}
