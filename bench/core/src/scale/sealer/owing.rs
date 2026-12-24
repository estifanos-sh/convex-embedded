//! The `sealer` row's turn costs: what one keys turn that nothing woke visits and reads stays flat
//! as the memberships a device owes offline, or the audiences it holds, grow tenfold; what the
//! trust check of one woken debt visits stays flat as the debts and audiences grow, and so do the
//! store operations of one withheld floor as the memberships it owes grow (docs/spec/sync/keys.yaml,
//! Owed, Hosted, Trusted, Borne; docs/spec/sync/sealer.yaml, Owes; Principle 7).

use std::path::Path;

use seal::Entropy;
use storage::{EmbeddedStore, KeyringsHeld};

use super::needed::keyless;
use super::{
    Account, MEMBERS, TABLE, audience, blank, delivered, delivered_store, fail, members_store,
};
use crate::scale::scratch;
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

/// The owner's device, admitted by `member0` to `n` vaults `member0` rooted, owing each the add of
/// `member1`, which waits on a vouch for that admission no held log gives: what the trust checks
/// of the turn that wakes every debt visit, a debt (docs/spec/sync/keys.yaml, Trusted).
fn vouching(dir: &Path, n: u64) -> Result<u64, String> {
    let mut entropy = Entropy::new([93; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let rooter = Account::new(&mut entropy, "member0").map_err(fail)?;
    let added = Account::new(&mut entropy, "member1").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    rooter.held(&mut entropy, false, &mut held).map_err(fail)?;
    added.held(&mut entropy, false, &mut held).map_err(fail)?;
    let mut rows = Vec::new();
    let mut owed = Vec::new();
    for at in 0..usize::try_from(n).unwrap_or(usize::MAX) {
        let vault = super::super::store::numbered_id(209, at);
        let member = super::super::store::numbered_id(210, at);
        audience(&mut entropy, &vault, &rooter, &[&owner], &mut held).map_err(fail)?;
        rows.push(delivered(TABLE, &vault, &[]));
        rows.push(delivered(
            MEMBERS,
            &member,
            &[("vault", &vault), ("user", "member1")],
        ));
        owed.push((vault, member));
    }
    let store =
        delivered_store(dir, "scale-sealer-vouching", rows).map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.turn(&store)?;
    let before = device.trusting();
    for (vault, member) in &owed {
        device.owe((TABLE, vault), "member1", (MEMBERS, member), false);
    }
    device.turn(&store)?;
    Ok((device.trusting() - before) / n.max(1))
}

/// The owner's device owing its own add by `n` memberships queued pushes inserted, lodged in the
/// reverse of their pushes' order: the store operations one withheld floor takes once the queue
/// was read (docs/spec/sync/keys.yaml, Borne).
fn bearing(dir: &Path, n: u64) -> Result<u64, String> {
    let store = super::withheld::queued(dir, "scale-sealer-bearing", (n, 0))
        .map_err(|error| error.to_string())?;
    let mut entropy = Entropy::new([94; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    for at in (0..usize::try_from(n).unwrap_or(usize::MAX)).rev() {
        let member = crate::fixture::minted(MEMBERS, at);
        device.owe((TABLE, "vault"), "owner", (MEMBERS, &member), false);
    }
    device.borne(&store, &[MEMBERS])?;
    let before = store.maintenance().counters().operations;
    if !device.borne(&store, &[MEMBERS])? {
        return Err("no owed membership bars the queue".to_owned());
    }
    Ok(store.maintenance().counters().operations - before)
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
    let dir = scratch(None, "owing");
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
    let mut flat = owing && holding;
    for (item, gate, unit, counts) in [
        (
            "sealer: the trust check of a woken debt over n debts and audiences",
            "visited",
            "a woken debt",
            (vouching(&dir, SIZES.0)?, vouching(&dir, SIZES.1)?),
        ),
        (
            "sealer: a withheld floor over n own memberships queued",
            "store operations",
            "a floor",
            (bearing(&dir, SIZES.0)?, bearing(&dir, SIZES.1)?),
        ),
    ] {
        let holds = counts.1 <= 2 * counts.0.max(1);
        lines.push(super::super::gate(
            item, gate, unit, SIZES, counts, "<= 2x", holds,
        ));
        flat &= holds;
    }
    Ok(flat)
}
