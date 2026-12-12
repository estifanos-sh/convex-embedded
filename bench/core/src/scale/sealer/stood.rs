//! A keyring's condition held to what ends it (docs/spec/sync/keys.yaml, Split, Added): a stop
//! at an undeclared suite, which no answer ends, against the answers that raise a split and end
//! one.

use kernel::Sealing;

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

pub(super) fn conditions() -> Result<[(&'static str, u64); 4], String> {
    let unrooted = unrooted()?;
    let unagreed = unagreed()?;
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
    ])
}
