//! The `sealer` row's turn costs: what one keys turn that nothing woke visits and reads stays flat
//! as the memberships a device owes offline, or the audiences it holds, grow tenfold
//! (docs/spec/sync/keys.yaml, Added, Hosted; docs/spec/sync/sealer.yaml, Owes; Principle 7).

use std::path::Path;

use seal::Entropy;
use storage::{EmbeddedStore, KeyringsHeld};

use super::needed::keyless;
use super::{Account, MEMBERS, TABLE, blank, fail, members_store};
use kernel::Sealing;

/// The memberships owed, or audiences held, at `n` and `10n`.
const SIZES: (u64, u64) = (100, 1_000);

/// One turn of `device` over `store` after a first that settled it: the visits `visited` counts
/// and the store operations it took.
fn turned(
    device: &mut Sealing,
    store: &EmbeddedStore,
    visited: fn(&Sealing) -> u64,
) -> Result<(u64, u64), String> {
    device.turn(store)?;
    let (visits, operations) = (visited(device), store.maintenance().counters().operations);
    device.turn(store)?;
    Ok((
        visited(device) - visits,
        store.maintenance().counters().operations - operations,
    ))
}

/// The owner's device owing `n` memberships of one vault the deployment delivered, each a user
/// whose account it has not read, as a device offline owes them.
fn owed(dir: &Path, n: u64) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new([95; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let vault = super::super::store::numbered_id(206, 0);
    let members: Vec<(String, String)> = (0..n)
        .map(|at| {
            let at = usize::try_from(at).unwrap_or(usize::MAX);
            (
                super::super::store::numbered_id(207, at),
                format!("user{at}"),
            )
        })
        .collect();
    let rows: Vec<(&str, &str)> = members
        .iter()
        .map(|(row, user)| (row.as_str(), user.as_str()))
        .collect();
    let store = members_store(dir, &vault, &rows).map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    for (row, user) in &rows {
        device.owe((TABLE, &vault), user, (MEMBERS, row), false);
    }
    turned(&mut device, &store, Sealing::owing)
}

/// The owner's device holding `n` keyless audiences it rooted, each its log alone.
fn held(dir: &Path, n: u64) -> Result<(u64, u64), String> {
    let mut entropy = Entropy::new([96; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for at in 0..n {
        keyless(
            &owner,
            &super::super::store::numbered_id(208, usize::try_from(at).unwrap_or(usize::MAX)),
            &mut held,
        )
        .map_err(fail)?;
    }
    let store = blank(dir, "scale-sealer-held").map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    turned(&mut device, &store, Sealing::unminting)
}

fn gated(lines: &mut Vec<String>, item: &str, (small, large): ((u64, u64), (u64, u64))) -> bool {
    let mut held = true;
    for (gate, counts) in [
        ("visited", (small.0, large.0)),
        ("store operations", (small.1, large.1)),
    ] {
        let holds = counts.1 <= 2 * counts.0.max(1);
        lines.push(super::super::gate(
            item, gate, "a turn", SIZES, counts, "<= 2x", holds,
        ));
        held &= holds;
    }
    held
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let owing = gated(
        lines,
        "sealer: a keys turn over n memberships owed offline",
        (owed(&dir, SIZES.0)?, owed(&dir, SIZES.1)?),
    );
    let holding = gated(
        lines,
        "sealer: a keys turn over n audiences held",
        (held(&dir, SIZES.0)?, held(&dir, SIZES.1)?),
    );
    Ok(owing && holding)
}
