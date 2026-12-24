//! The `sealer` row's roots signed again: a device's successors of one row, its account log
//! unmoved, are each a log of their own, and so is a row's root signed after its first was reaped
//! unkeyed (docs/spec/sync/keys.yaml, Succeeded).

use std::collections::BTreeSet;

use kernel::Sealing;
use seal::Entropy;
use seal::layout::Op;
use storage::KeyringsHeld;

use super::{Account, TABLE, fail};

/// The successors one device signs of one row, at `n` and `10n`.
const SIZES: (u32, u32) = (10, 100);

/// Alice, and what her device's store holds of her own account.
fn alice() -> Result<(Account, KeyringsHeld), String> {
    let mut entropy = Entropy::new([101; 32]);
    let alice = Account::new(&mut entropy, "alice").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    alice.held(&mut entropy, true, &mut held).map_err(fail)?;
    Ok((alice, held))
}

/// The distinct roots of `n` successors, each of the one before, that one device signs of one row.
fn successors(n: u32) -> Result<u64, String> {
    let (alice, held) = alice()?;
    let row = super::super::store::numbered_id(213, 0);
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    let mut prior = device.sign_root((TABLE, &row), None)?;
    let mut roots = BTreeSet::from([prior]);
    for at in 1..=n {
        prior = device.sign_root(
            (TABLE, &row),
            Some(Op::Succeeds {
                root: prior,
                length: 2,
                tip: [at.to_le_bytes()[0]; 32],
                successions: at,
                generations: at,
            }),
        )?;
        roots.insert(prior);
    }
    Ok(roots.len() as u64 - 1)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let (few, many) = (successors(SIZES.0)?, successors(SIZES.1)?);
    let distinct = few == u64::from(SIZES.0) && many == u64::from(SIZES.1);
    lines.push(super::super::gate(
        "sealer: n successors one device signs of one row, its account log unmoved",
        "distinct",
        "roots",
        (u64::from(SIZES.0), u64::from(SIZES.1)),
        (few, many),
        "= n",
        distinct,
    ));
    let (alice, held) = alice()?;
    let row = super::super::store::numbered_id(213, 1);
    let mut device = Sealing::load(&alice.seed, "alice", held)?;
    let first = device.sign_root((TABLE, &row), None)?;
    let reaped = u64::from(device.sign_root((TABLE, &row), None)? == first);
    lines.push(super::super::gate(
        "sealer: a row rooted again after its unkeyed root was reaped",
        "repeated",
        "roots",
        (1, 1),
        (reaped, reaped),
        "= 0",
        reaped == 0,
    ));
    Ok(distinct && reaped == 0)
}
