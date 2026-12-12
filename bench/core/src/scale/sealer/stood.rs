//! A keyring's condition held to what ends it (docs/spec/sync/keys.yaml, Split, Added): a stop
//! at an undeclared suite, which no answer ends, against the answers that raise a split and end
//! one.

use std::path::Path;

use kernel::Sealing;
use storage::KeyringSplit;
use value::{Hex, Value};

use super::carried::{answered, forked, outrun, tip, tipped};
use super::{TABLE, fail};

/// docs/spec/sync/keys.yaml, Split, Succeeded: an owner of two members whose audience's keyring
/// is answered an entry a member's device signed in its kept tip's place: as it stood, and after
/// an answer of an entry of suite 3 past its tip stopped it. Whether the first signs a successor,
/// and whether the second's next seal is refused unsuited and it signs none, where a stop an
/// unverified answer turns into a split roots a successor under the entries this version read.
fn unrooted() -> Result<[bool; 2], String> {
    let mut outcomes = Vec::with_capacity(2);
    for stopped in [false, true] {
        let vault = super::attacks::vault([96; 32], "unrooted", 2)?;
        let other = vault.others.first().ok_or("an audience of no members")?;
        let root = vault.deployment.root;
        let held = super::copied(&vault.held);
        let (_, apart, length) = forked(&held, &root, &other.device)?;
        let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
        owning
            .seal((TABLE, "unrooted"), super::FIELD, b"before")
            .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
        if stopped {
            owning.answer(vec![outrun(&root, length)]);
        }
        owning.answer(vec![tipped(&root, length, &apart)]);
        let refusal = owning
            .seal((TABLE, "unrooted"), super::FIELD, b"after")
            .err();
        let sent = owning.appends().len();
        let rooted = owning.reroot()?;
        let signed = owning.appends().len();
        outcomes.push((refusal, sent, rooted, signed));
    }
    match outcomes.as_slice() {
        [split, stood] => Ok([
            split.1 == 0 && split.2 && split.3 > 0,
            stood.0.as_deref() == Some("unsuited") && stood.1 == 0 && !stood.2 && stood.3 == 0,
        ]),
        _ => Err("an audience answered other than twice".to_owned()),
    }
}

/// docs/spec/sync/keys.yaml, Split, Added, Generation: an owner removing the second of two
/// members, the first's account log answered an entry of suite 3 past its tip, then an entry its
/// device signed in its kept tip's place, then that tip again. Whether the removal is refused
/// unsuited once the log stops, and refused so still, signing nothing, after the two answers,
/// where a stop that a split replaces ends with the answer that ends the split.
fn unagreed() -> Result<[bool; 2], String> {
    let vault = super::attacks::vault([97; 32], "unagreed", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let account = other.root().map_err(fail)?;
    let own = vault.owner.root().map_err(fail)?;
    let held = super::copied(&vault.held);
    let (_, whole) = tip(&held, &own)?;
    let (kept, apart, length) = forked(&held, &account, &other.device)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "unagreed"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    owning.answer(vec![answered(&own, whole, &[]), outrun(&account, length)]);
    let stopped = owning.removable((TABLE, "unagreed"), "member1").err();
    owning.answer(vec![tipped(&account, length, &apart)]);
    owning.answer(vec![tipped(&account, length, &kept)]);
    let refusal = owning.removable((TABLE, "unagreed"), "member1").err();
    let rekeyed = owning.remove((TABLE, "unagreed"), "member1")?;
    let signed = !owning.appends().is_empty();
    Ok([
        stopped.as_deref() == Some("unsuited"),
        refusal.as_deref() == Some("unsuited") && !rekeyed && !signed,
    ])
}

/// docs/spec/sync/keys.yaml, Split, Held, Added: an owner removing the second of two members, the
/// first's account log answered an entry its device signed in its kept tip's place, the owner's
/// store then kept and opened again, no answer since, and the log answered holding its kept tip.
/// Whether the removal re-keys nothing before the reopen; re-keys nothing after it, signing
/// nothing, where a split held only beside the answer that raised it ends with the process and
/// the device wraps the member whose log it holds split; and re-keys, wrapping that member, once
/// the answer agrees.
fn reparted(dir: &Path) -> Result<[bool; 3], String> {
    let vault = super::attacks::vault([98; 32], "reparted", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let account = other.root().map_err(fail)?;
    let held = super::copied(&vault.held);
    let (kept, apart, length) = forked(&held, &account, &other.device)?;
    let store = super::keyed(dir, "scale-sealer-reparted", &held)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "reparted"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    owning.answer(vec![tipped(&account, length, &apart)]);
    let split = !owning.remove((TABLE, "reparted"), "member1")?;
    let mut owning = super::restart(owning, &vault.owner.seed, "owner", &store, [99; 32])?;
    let splits = store
        .keyrings()
        .held("bench")
        .map_err(|error| error.to_string())?
        .splits;
    let held = splits
        == [KeyringSplit {
            root: account,
            apart: vec![other.device.key()],
        }];
    let rekeyed = owning.remove((TABLE, "reparted"), "member1")?;
    let signed = !owning.appends().is_empty();
    owning.answer(vec![tipped(&account, length, &kept)]);
    let agreed = owning.remove((TABLE, "reparted"), "member1")?;
    let member = Value::String(Hex::encode(&account));
    let wrapped = owning.appends().iter().any(|append| {
        matches!(
            append.args.get("wraps"),
            Some(Value::Array(wraps)) if wraps.iter().any(|wrap| wrap.get("member") == Some(&member))
        )
    });
    Ok([split, held && !rekeyed && !signed, agreed && wrapped])
}

/// docs/spec/sync/keys.yaml, Split, Held, Added: an owner removing the second of two members, the
/// first's account log answered between two keeps of the owner's store: apart and then holding
/// its kept tip; and, a split of it kept already, holding its kept tip and then apart. Whether
/// the store opened again holds no split after the first, the removal re-keying, and holds the
/// second's, the removal re-keying nothing, where a store that takes a turn's splits and the
/// splits it ended in one fixed order keeps the one that ended or ends the one that stands.
fn reagreed(dir: &Path) -> Result<[bool; 2], String> {
    let mut outcomes = [false; 2];
    for (again, outcome) in outcomes.iter_mut().enumerate() {
        let vault = super::attacks::vault([102; 32], "reagreed", 2)?;
        let other = vault.others.first().ok_or("an audience of no members")?;
        let account = other.root().map_err(fail)?;
        let held = super::copied(&vault.held);
        let (kept, apart, length) = forked(&held, &account, &other.device)?;
        let name = ["scale-sealer-reagreed", "scale-sealer-reagreed-again"][again];
        let store = super::keyed(dir, name, &held)?;
        let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
        owning
            .seal((TABLE, "reagreed"), super::FIELD, b"before")
            .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
        owning.answer(vec![tipped(&account, length, &apart)]);
        if again == 1 {
            owning = super::restart(owning, &vault.owner.seed, "owner", &store, [103; 32])?;
        }
        owning.answer(vec![tipped(&account, length, &kept)]);
        if again == 1 {
            owning.answer(vec![tipped(&account, length, &apart)]);
        }
        let mut owning = super::restart(owning, &vault.owner.seed, "owner", &store, [104; 32])?;
        let splits = store
            .keyrings()
            .held("bench")
            .map_err(|error| error.to_string())?
            .splits;
        let rekeyed = owning.remove((TABLE, "reagreed"), "member1")?;
        *outcome = if again == 1 {
            splits.len() == 1 && !rekeyed
        } else {
            splits.is_empty() && rekeyed
        };
    }
    Ok(outcomes)
}

/// docs/spec/sync/keys.yaml, Split, Held, Succeeded: an owner whose audience's log is answered an
/// entry a member's device signed in its kept tip's place, its store then kept and opened again,
/// no answer since. Whether its next seal is refused before the reopen and after it, where a
/// split that ends with the process seals on under the log it held split.
fn reraised(dir: &Path) -> Result<[bool; 2], String> {
    let vault = super::attacks::vault([100; 32], "reraised", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let root = vault.deployment.root;
    let held = super::copied(&vault.held);
    let (_, apart, length) = forked(&held, &root, &other.device)?;
    let store = super::keyed(dir, "scale-sealer-reraised", &held)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "reraised"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    owning.answer(vec![tipped(&root, length, &apart)]);
    let raised = owning
        .seal((TABLE, "reraised"), super::FIELD, b"apart")
        .is_err();
    let mut owning = super::restart(owning, &vault.owner.seed, "owner", &store, [101; 32])?;
    let stands = owning
        .seal((TABLE, "reraised"), super::FIELD, b"reopened")
        .is_err();
    Ok([raised, stands])
}

pub(super) fn conditions(dir: &Path) -> Result<[(&'static str, u64); 11], String> {
    let unrooted = unrooted()?;
    let unagreed = unagreed()?;
    let reparted = reparted(dir)?;
    let reraised = reraised(dir)?;
    let reagreed = reagreed(dir)?;
    Ok([
        (
            "audience whose log is answered apart signs its successor",
            u64::from(unrooted[0]),
        ),
        (
            "audience keyring stopped at an undeclared suite and then answered apart stays stopped and signs no successor",
            u64::from(unrooted[1]),
        ),
        (
            "removal beside a member whose account log stopped at an undeclared suite is refused unsuited",
            u64::from(unagreed[0]),
        ),
        (
            "account log stopped at an undeclared suite, answered apart and then in agreement, stays stopped",
            u64::from(unagreed[1]),
        ),
        (
            "removal beside a member whose account log is answered apart re-keys nothing before a reopen",
            u64::from(reparted[0]),
        ),
        (
            "account log answered apart is split still once its store is opened again, held against the device that signed both entries, and the device signs nothing beside it",
            u64::from(reparted[1]),
        ),
        (
            "account log split across a reopen is not split once an answer holds its kept tip",
            u64::from(reparted[2]),
        ),
        (
            "audience whose log is answered apart is refused its next seal",
            u64::from(reraised[0]),
        ),
        (
            "audience whose log is answered apart is split still once its store is opened again",
            u64::from(reraised[1]),
        ),
        (
            "account log answered apart and then in agreement before its store is kept is not split once the store is opened again",
            u64::from(reagreed[0]),
        ),
        (
            "account log whose kept split an answer ends and another raises again before its store is kept is split once the store is opened again",
            u64::from(reagreed[1]),
        ),
    ])
}
