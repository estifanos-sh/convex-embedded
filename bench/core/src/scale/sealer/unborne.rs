//! The `sealer` row's uncarried root: a device owing its own membership of an audience row the
//! deployment holds unrooted, where neither the row nor the membership is an insert it has not
//! yet pushed, signs no root, for a root rides only with the record that inserts its carrier, and
//! a seal to the row is refused, never left waiting (docs/spec/sync/keys.yaml, Borne).

use std::path::Path;

use seal::Entropy;
use storage::KeyringsHeld;
use value::Value;

use super::{Account, FIELD, MEMBERS, TABLE, blank, fail, members_store};
use crate::scale::scratch;
use kernel::Sealing;

/// The rootless audiences a device owes its membership of, at `n` and `10n`.
const SIZES: (u64, u64) = (100, 1_000);

/// A row id this device minted in `table`, numbered `at`.
fn minted(table: &str, at: u8) -> String {
    let mut bits = [0xe7; 16];
    bits[15] = at;
    value::Minted { table, bits }.text()
}

/// The deployment's answer to each row find or ring `device` asks: no root.
fn unrooted(device: &mut Sealing) -> Vec<remote::KeyringAnswer> {
    device
        .reads()
        .into_keys()
        .filter_map(|key| {
            let result = if key.starts_with("find:") {
                Value::Array(Vec::new())
            } else if key.starts_with("ring:") {
                let mut ring = value::Object::with_capacity(1);
                ring.insert("roots", Value::Array(Vec::new()));
                Value::Object(ring)
            } else {
                return None;
            };
            Some(remote::KeyringAnswer::Read {
                key,
                result: Ok(result),
            })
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
    let answers = unrooted(&mut device);
    device.answer(answers);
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
        let answers = unrooted(&mut device);
        device.answer(answers);
        device.advance(&store)?;
        sealed = device.seal_online((TABLE, &row), FIELD, &Value::Null.encode());
    }
    let refused = sealed.is_err_and(|error| error != "loading");
    Ok((sent, u64::from(!refused)))
}

/// Whether a seal to a room this device minted, whose own membership it minted too, neither yet
/// filed, was refused before the keys signed the root that room's insert carries: it waits.
fn minted_refused(dir: &Path) -> Result<u64, String> {
    let (row, member) = (minted(TABLE, 1), minted(MEMBERS, 2));
    let mut entropy = Entropy::new([98; 32]);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    let store = blank(dir, "scale-sealer-minted").map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.found(&[alice.root().map_err(fail)?]);
    device.owe((TABLE, &row), "alice", (MEMBERS, &member), false);
    let mut sealed = device.seal_stored(&store, (TABLE, &row), FIELD, &Value::Null.encode());
    if sealed.as_ref().is_err_and(|error| error == "loading") {
        let answers = unrooted(&mut device);
        device.answer(answers);
        sealed = device.seal_stored(&store, (TABLE, &row), FIELD, &Value::Null.encode());
    }
    Ok(u64::from(sealed.is_err_and(|error| error != "loading")))
}

/// The debts a seal to one of `n` rootless audiences visits to learn whether a root of it is
/// carried, and the rows it resolves, each audience owed this device's membership and none
/// carried.
fn visited(dir: &Path, n: u64) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new([99; 32]);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    let store = blank(dir, "scale-sealer-visited").map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    device.found(&[alice.root().map_err(fail)?]);
    let rows: Vec<String> = (0..usize::try_from(n).unwrap_or(usize::MAX))
        .map(|at| super::super::store::numbered_id(211, at))
        .collect();
    for (at, row) in rows.iter().enumerate() {
        let member = super::super::store::numbered_id(212, at);
        device.owe((TABLE, row), "alice", (MEMBERS, &member), false);
    }
    let row = rows.first().ok_or("no audience")?;
    device
        .seal_stored(&store, (TABLE, row), FIELD, &Value::Null.encode())
        .err()
        .filter(|error| error == "loading")
        .ok_or("a first seal that did not wait on its find")?;
    let answers = unrooted(&mut device);
    device.answer(answers);
    let before = (device.carrying(), device.resolving());
    drop(device.seal_stored(&store, (TABLE, row), FIELD, &Value::Null.encode()));
    Ok((device.carrying() - before.0, device.resolving() - before.1))
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "unborne");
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
    let refused = minted_refused(&dir)?;
    lines.push(super::super::gate(
        "sealer: a seal to a room minted with its membership, before its root is signed",
        "refused",
        "seals",
        (1, 1),
        (refused, refused),
        "= 0",
        refused == 0,
    ));
    let (small, large) = (visited(&dir, SIZES.0)?, visited(&dir, SIZES.1)?);
    let mut flat = true;
    for (gate, unit, counts) in [
        ("visited", "debts", (small.0, large.0)),
        ("resolved", "rows", (small.1, large.1)),
    ] {
        let holds = counts.1 <= 2 * counts.0.max(1);
        flat &= holds;
        lines.push(super::super::gate(
            "sealer: a seal to one of n rootless audiences owed this device's membership",
            gate,
            unit,
            SIZES,
            counts,
            "<= 2x",
            holds,
        ));
    }
    Ok(sent == 0 && unrefused == 0 && refused == 0 && flat)
}
