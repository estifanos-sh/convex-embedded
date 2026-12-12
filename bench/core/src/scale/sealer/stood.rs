//! A keyring's condition held to what ends it (docs/spec/sync/keys.yaml, Split, Added, Condition):
//! a stop at an undeclared suite, which no answer ends, against the answers that raise a split and
//! end one; an answer judged whole, in whatever order its entries come; and the store, which
//! holds one of the two under a root.

use std::path::Path;

use kernel::Sealing;
use seal::layout::{Anchor, Entry, Kind, Member, Op};
use storage::{KeyringEntry, KeyringSplit, KeyringStop, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::carried::{answered, forked, outrun, tip, tipped};
use super::invites::{URL, entries_of};
use super::{TABLE, encoded, fail};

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

/// An entry of the undeclared suite `suite`: 3, as a later version would write one, or the
/// retired 1, whose bytes order before an entry's of this version's suite.
fn later(suite: u32) -> KeyringEntry {
    let mut later = value::Writer::new();
    later.u32(suite);
    KeyringEntry {
        bytes: later.finish(),
        recipients: Vec::new(),
    }
}

/// An entry `signer` signed on the tip `prev`, which decodes and which an account's log refuses.
fn extension(signer: &seal::Device, prev: Digest) -> Result<KeyringEntry, String> {
    let fresh = seal::Device::new(&[106; 32]).map_err(fail)?;
    let entry = Entry::signed(
        signer,
        prev,
        None,
        Op::Invite {
            key: fresh.key(),
            recipient: fresh.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    Ok(KeyringEntry {
        bytes: encoded(&entry, Entry::encode),
        recipients: Vec::new(),
    })
}

/// What an owner's removal of the second of two members comes to once the first's account log
/// is answered once: with `case` 0, an entry apart at its kept tip's place beside an entry of
/// suite 3 at its length; with 1, an entry at its length beside one of suite 3 past it; with 2,
/// two entries at its length, one of the retired suite 1, and then its kept tip; the entries
/// before that tip in the other order with `reversed`. The refusal as the removal's write is made,
/// and whether it re-keys.
fn judged(case: usize, reversed: bool) -> Result<(Option<String>, bool), String> {
    let vault = super::attacks::vault([107; 32], "judged", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let account = other.root().map_err(fail)?;
    let own = vault.owner.root().map_err(fail)?;
    let held = super::copied(&vault.held);
    let (_, whole) = tip(&held, &own)?;
    let (prev, _) = tip(&held, &account)?;
    let (kept, apart, length) = forked(&held, &account, &other.device)?;
    let next = extension(&other.device, prev)?;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", held)?;
    owning
        .seal((TABLE, "judged"), super::FIELD, b"before")
        .map_err(|refusal| format!("an owner that seals nothing to its audience: {refusal}"))?;
    let mut entries = match case {
        0 => vec![(length - 1, apart), (length, later(3))],
        1 => vec![(length, next), (length + 1, later(3))],
        _ => vec![(length, next), (length, later(1))],
    };
    if reversed {
        entries.reverse();
    }
    if case == 2 {
        entries.push((length - 1, kept));
    }
    let entries: Vec<(usize, &KeyringEntry)> =
        entries.iter().map(|(at, entry)| (*at, entry)).collect();
    owning.answer(vec![
        answered(&own, whole, &[]),
        answered(&account, length + 2, &entries),
    ]);
    let refusal = owning.removable((TABLE, "judged"), "member1").err();
    let rekeyed = owning.remove((TABLE, "judged"), "member1")?;
    Ok((refusal, rekeyed))
}

/// docs/spec/sync/keys.yaml, Added, Split, Condition: an account log answered once, its entries
/// in two orders: an entry apart below its kept tip beside an entry of suite 3 at its length; an
/// entry at its length beside one of suite 3 past it; and its kept tip beside two entries at its
/// length, one of the retired suite 1. Whether the first is a split in both orders, the removal
/// beside it re-keying nothing and refused nothing; the second a stop in both, the removal refused
/// unsuited; and the third neither, the removal re-keying, where an answer taken entry by entry in
/// the order it came stops at the undeclared entry it meets first and never meets the rest.
fn unordered() -> Result<[bool; 3], String> {
    let mut outcomes = [true; 3];
    for reversed in [false, true] {
        outcomes[0] &= judged(0, reversed)? == (None, false);
        outcomes[1] &= judged(1, reversed)? == (Some("unsuited".to_owned()), false);
        outcomes[2] &= judged(2, reversed)? == (None, true);
    }
    Ok(outcomes)
}

/// docs/spec/sync/keys.yaml, Split, Condition: a member whose audience's keyring is answered an
/// `Invite` its owner signed at its length: as it stood, and after an entry of suite 3 there
/// stopped it. Whether the first verifies the entry, its log one longer, and the second keeps its
/// log as the stop left it and is refused its next seal unsuited still, where a stopped keyring
/// that takes what a later answer holds in the stop's place grows a log it never signs or seals
/// under.
fn ungrown() -> Result<[bool; 2], String> {
    let mut vault = super::attacks::vault([110; 32], "ungrown", 1)?;
    let root = vault.deployment.root;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
    owning.invite((TABLE, "ungrown"), URL)?;
    let invite = owning
        .appends()
        .first()
        .map(entries_of)
        .and_then(|entries| entries.into_iter().next())
        .ok_or("an invite that appended no entry")?;
    let invite = KeyringEntry {
        bytes: invite,
        recipients: Vec::new(),
    };
    let other = vault.others.first().ok_or("an audience of no members")?;
    let accounts = [&vault.owner, other];
    let held = super::member(
        &mut vault.entropy,
        other,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let (_, length) = tip(&held, &root)?;
    let mut outcomes = [false; 2];
    for (stopped, outcome) in outcomes.iter_mut().enumerate() {
        let mut author = Sealing::load(&other.seed, "member0", super::copied(&held))?;
        author.seal((TABLE, "ungrown"), super::FIELD, b"before")?;
        if stopped == 1 {
            author.answer(vec![outrun(&root, length)]);
        }
        author.answer(vec![answered(&root, length + 1, &[(length, &invite)])]);
        let grown = author.log((TABLE, "ungrown")).len();
        let refused = author
            .seal((TABLE, "ungrown"), super::FIELD, b"after")
            .is_err_and(|refusal| refusal == "unsuited");
        *outcome = if stopped == 1 {
            grown == length && refused
        } else {
            grown == length + 1 && !refused
        };
    }
    Ok(outcomes)
}

/// docs/spec/sync/keys.yaml, Condition, Ordered: an owner that signed an `Invite` on its
/// audience's keyring and is answered the append in order, the deployment's head its entry: as
/// the keyring stood, and after an entry of suite 3 at its length stopped it before that answer
/// came. Whether the first takes its entry, its log one longer and kept, and the second takes
/// none, its log and its store as the stop left them and its next seal refused unsuited, where an
/// append's answer that pushes this device's own entries past a stop grows a log it neither signs
/// on nor seals under.
fn unappended() -> Result<[bool; 2], String> {
    let vault = super::attacks::vault([111; 32], "unappended", 1)?;
    let root = vault.deployment.root;
    let (_, length) = tip(&vault.held, &root)?;
    let mut outcomes = [false; 2];
    for (stopped, outcome) in outcomes.iter_mut().enumerate() {
        let mut owning = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
        owning.invite((TABLE, "unappended"), URL)?;
        let appends = owning.appends();
        let append = appends.first().ok_or("an invite that appended nothing")?;
        let signed = entries_of(append);
        let last = signed.last().ok_or("an invite that appended no entry")?;
        let head = seal::read(last, Entry::decode)
            .and_then(|entry| entry.digest())
            .map_err(fail)?;
        if stopped == 1 {
            owning.answer(vec![outrun(&root, length)]);
        }
        let mut answer = value::Object::with_capacity(3);
        answer.insert("root", Value::String(Hex::encode(&root)));
        answer.insert("head", Value::String(Hex::encode(&head)));
        answer.insert("length", super::number(length + signed.len()));
        owning.answer(vec![remote::KeyringAnswer::Appended {
            id: append.id,
            result: Ok(Value::Object(answer)),
        }]);
        let grown = owning.log((TABLE, "unappended")).len();
        let kept: usize = owning
            .kept()
            .logs
            .iter()
            .filter(|(kept, _)| *kept == root)
            .map(|(_, entries)| entries.len())
            .sum();
        let refused = owning
            .seal((TABLE, "unappended"), super::FIELD, b"after")
            .is_err_and(|refusal| refusal == "unsuited");
        *outcome = if stopped == 1 {
            grown == length && kept == 0 && refused
        } else {
            grown == length + signed.len() && kept == signed.len() && !refused
        };
    }
    Ok(outcomes)
}

/// docs/spec/sync/keys.yaml, Condition, Rooted: a device that signed its account's root and is
/// answered the append in order: as its keyring stood, and after an entry of suite 3 at the
/// root's own place stopped that keyring before the answer came. Whether the first holds its
/// account and keeps its root, and the second holds no account, keeps the stop and no entry and
/// is refused unsuited, where a rooting that sets a fresh keyring in the stopped one's place ends
/// a stop no answer ends.
fn unreplaced() -> Result<[bool; 2], String> {
    let mut outcomes = [false; 2];
    for (stopped, outcome) in outcomes.iter_mut().enumerate() {
        let mut device = Sealing::load(&[112; 32], "solo", KeyringsHeld::default())?;
        device.root()?;
        let appends = device.appends();
        let append = appends.first().ok_or("no account root appended")?;
        let signed = entries_of(append);
        let first = signed.first().ok_or("an account root of no entry")?;
        let root = seal::read(first, Entry::decode)
            .and_then(|entry| entry.digest())
            .map_err(fail)?;
        if stopped == 1 {
            device.answer(vec![outrun(&root, 0)]);
        }
        device.answer(vec![remote::KeyringAnswer::Appended {
            id: append.id,
            result: super::head(append).map_err(remote::KeyringRefusal::plain),
        }]);
        let refusal = device
            .state_when(true)
            .err()
            .and_then(|failure| failure.refusal);
        let kept = device.kept();
        let logged = kept.logs.iter().any(|(kept, _)| *kept == root);
        let stops: Vec<(Digest, u32)> = kept
            .stops
            .iter()
            .map(|stop| (stop.root, stop.suite))
            .collect();
        *outcome = if stopped == 1 {
            !device.account()
                && !logged
                && stops == [(root, 3)]
                && refusal.as_deref() == Some("unsuited")
        } else {
            device.account() && logged && stops.is_empty() && refusal.is_none()
        };
    }
    Ok(outcomes)
}

/// What an answer came to: the entries its keyring's log verified, the removals still owed, the
/// entries and the wraps of that keyring kept, the stops kept, and the refusal of its next seal.
type Outlasted = (usize, usize, usize, usize, Vec<KeyringStop>, Option<String>);

/// The read an append's answer comes beside in one answer: before it with `first`, or after; an
/// entry of suite 3 ending it with `stops`; and, with `awaits`, holding past the append an `Add`
/// the first member's device signed of an account the owner holds no log of, that account's log
/// answered only afterwards.
#[derive(Clone, Copy)]
struct Beside {
    first: bool,
    stops: bool,
    awaits: bool,
}

/// An `Add` of `account` the first member's device signed on the audience log's `last` entry,
/// anchored at the tip `vault` holds of that member's account log.
fn added(
    vault: &super::attacks::Vault,
    last: &KeyringEntry,
    account: &super::Account,
) -> Result<KeyringEntry, String> {
    let other = vault.others.first().ok_or("an audience of no members")?;
    let (anchored, length) = tip(&vault.held, &other.root().map_err(fail)?)?;
    let prev = seal::read(&last.bytes, Entry::decode)
        .and_then(|entry| entry.digest())
        .map_err(fail)?;
    let entry = Entry::signed(
        &other.device,
        prev,
        Some(Anchor {
            length: u32::try_from(length).map_err(|error| error.to_string())?,
            tip: anchored,
        }),
        Op::Add {
            member: Member {
                kind: Kind::Account,
                key: account.root().map_err(fail)?,
            },
            recipient: Some(account.public),
            via: Vec::new(),
            public: None,
        },
    )
    .map_err(fail)?;
    Ok(KeyringEntry {
        bytes: encoded(&entry, Entry::encode),
        recipients: Vec::new(),
    })
}

/// docs/spec/sync/keys.yaml, Ordered, Split: an owner that removed the second of two members,
/// its `Remove` and `Key` answered in order: alone with `beside` none, or in one answer with the
/// read `beside` names, of the keyring holding them and what that read holds past them, so a
/// keyring it stops is stopped before its log verifies through the append. What the answers came
/// to, and the length of the log the owner was answered.
fn ordered(beside: Option<Beside>) -> Result<(Outlasted, usize), String> {
    let mut vault = super::attacks::vault([113; 32], "outlasted", 2)?;
    let root = vault.deployment.root;
    let late = super::Account::new(&mut vault.entropy, "late").map_err(fail)?;
    let mut answered_length = 0;
    let mut owning = Sealing::load(&vault.owner.seed, "owner", super::copied(&vault.held))?;
    if !owning.remove((TABLE, "outlasted"), "member1")? {
        return Err("a removal that re-keys nothing".to_owned());
    }
    for _ in 0..4 {
        let appends = owning.appends();
        if appends.is_empty() {
            break;
        }
        let before = vault.deployment.entries.len();
        let mut answers = Vec::with_capacity(appends.len() + 1);
        for append in &appends {
            answers.push(remote::KeyringAnswer::Appended {
                id: append.id,
                result: vault
                    .deployment
                    .append(&append.args)
                    .map_err(remote::KeyringRefusal::plain),
            });
        }
        let length = vault.deployment.entries.len();
        answered_length = answered_length.max(length);
        if let Some(beside) = beside
            && length > before
        {
            let last = vault.deployment.entries.last().ok_or("an empty log")?;
            let past = [added(&vault, last, &late)?, later(3)];
            let mut read: Vec<(usize, &KeyringEntry)> = (before..length)
                .zip(vault.deployment.entries.iter().skip(before))
                .collect();
            let held = [beside.awaits, beside.stops];
            for (entry, _) in past.iter().zip(held).filter(|(_, held)| *held) {
                read.push((read.len() + before, entry));
            }
            answered_length = before + read.len() - usize::from(beside.stops);
            let read = answered(&root, before + read.len(), &read);
            answers.insert(if beside.first { 0 } else { answers.len() }, read);
        }
        owning.answer(answers);
    }
    if beside.is_some_and(|beside| beside.awaits) {
        owning.answer(vec![remote::KeyringAnswer::Read {
            key: format!("entries:{}", Hex::encode(&late.root().map_err(fail)?)),
            result: Ok(super::log_answer(&late.log)),
        }]);
    }
    let verified = owning.log((TABLE, "outlasted")).len();
    let owed = owning.owed();
    let kept = owning.kept();
    let logged = kept
        .logs
        .iter()
        .filter(|(kept, _)| *kept == root)
        .map(|(_, entries)| entries.len())
        .sum();
    let wraps = kept.wraps.iter().filter(|wrap| wrap.root == root).count();
    let refusal = owning
        .seal((TABLE, "outlasted"), super::FIELD, b"after")
        .err();
    Ok((
        (verified, owed, logged, wraps, kept.stops, refusal),
        answered_length,
    ))
}

/// docs/spec/sync/keys.yaml, Ordered, Split: whether a removal answered in order is verified,
/// paid and its generation's wrap kept; and whether one a stop comes beside in the same answer,
/// after the append's answer and before it, comes to the same log, the same owes and the same
/// wraps, the stop kept and the next seal refused unsuited, where a stop that owes again what its
/// log goes on to verify leaves a removal the deployment ordered owed for good and drops the
/// generation it opened.
fn outlasted() -> Result<[bool; 3], String> {
    let stopped = |first| {
        Some(Beside {
            first,
            stops: true,
            awaits: false,
        })
    };
    let ((verified, owed, logged, wraps, stops, refusal), length) = ordered(None)?;
    let root = super::attacks::vault([113; 32], "outlasted", 2)?
        .deployment
        .root;
    let stood = (
        verified,
        owed,
        logged,
        wraps,
        vec![KeyringStop { root, suite: 3 }],
        Some("unsuited".to_owned()),
    );
    Ok([
        verified == length
            && owed == 0
            && logged > 0
            && wraps > 0
            && stops.is_empty()
            && refusal.is_none(),
        ordered(stopped(false))?.0 == stood,
        ordered(stopped(true))?.0 == stood,
    ])
}

/// docs/spec/sync/keys.yaml, Ordered, Split: an owner's removal answered in order and then a read
/// holding, past it, an `Add` of an account the owner holds no log of, that account's log answered
/// afterwards: whether the removal is verified, paid and its generation's wrap kept once the log
/// arrives; and whether one the read also stops comes to the same log, owes and wraps, the stop
/// kept and the next seal refused unsuited, where a stopped keyring that owes its append again
/// while its log waits on an account leaves a removal that log goes on to verify owed for good.
fn awaited() -> Result<[bool; 2], String> {
    let beside = |stops| {
        Some(Beside {
            first: false,
            stops,
            awaits: true,
        })
    };
    let ((verified, owed, logged, wraps, stops, refusal), length) = ordered(beside(false))?;
    let root = super::attacks::vault([113; 32], "outlasted", 2)?
        .deployment
        .root;
    let stood = (
        verified,
        owed,
        logged,
        wraps,
        vec![KeyringStop { root, suite: 3 }],
        Some("unsuited".to_owned()),
    );
    Ok([
        verified == length
            && owed == 0
            && logged > 0
            && wraps > 0
            && stops.is_empty()
            && refusal.is_none(),
        ordered(beside(true))?.0 == stood,
    ])
}

/// docs/spec/sync/keys.yaml, Ordered: an owner's removal whose entries a read holds at their
/// places, with another member's `Add` past them, before the append's own answer comes: as the
/// keyring stood, and with an entry of suite 3 ending that read. Whether each comes to what the
/// answer coming first comes to, the removal verified and paid and its generation's wrap kept,
/// the stopped one refused its next seal unsuited, where an append judged in order only while its
/// last entry is the keyring's tip is owed again, and its generation dropped, for whatever another
/// device appended behind it.
fn followed() -> Result<[bool; 2], String> {
    let beside = |first, stops| {
        Some(Beside {
            first,
            stops,
            awaits: true,
        })
    };
    let (answered, _) = ordered(beside(false, false))?;
    let paid = answered.1 == 0 && answered.3 > 0 && answered.5.is_none();
    Ok([
        paid && ordered(beside(true, false))?.0 == answered,
        paid && ordered(beside(true, true))?.0 == ordered(beside(false, true))?.0,
    ])
}

/// docs/spec/sync/keys.yaml, Split, Anchored: an owner whose store holds its audience's log, an
/// `Invite` the first member's device signed at its tip, and no log of that member's account, so
/// its audience's log waits for that account's: answered that account's log as it is, and answered
/// an entry of suite 3 in its first place. Whether the first ends the wait, the audience's log
/// verified through the `Invite` and its next seal, offline, opened under the wrap its store held
/// (docs/spec/sync/keys.yaml, Held); and whether the second ends it too, the audience's keyring
/// stopped with the account's, no entry of it verified, both stops kept and the seal refused
/// unsuited, where an audience that waits on an account log this version reads no entry of waits
/// on a length no answer brings.
fn unread() -> Result<[bool; 2], String> {
    let vault = super::attacks::vault([114; 32], "unread", 2)?;
    let other = vault.others.first().ok_or("an audience of no members")?;
    let account = other.root().map_err(fail)?;
    let root = vault.deployment.root;
    let (anchored, length) = tip(&vault.held, &account)?;
    let (prev, whole) = tip(&vault.held, &root)?;
    let whole = whole + 1;
    let fresh = seal::Device::new(&[115; 32]).map_err(fail)?;
    let invite = Entry::signed(
        &other.device,
        prev,
        Some(Anchor {
            length: u32::try_from(length).map_err(|error| error.to_string())?,
            tip: anchored,
        }),
        Op::Invite {
            key: fresh.key(),
            recipient: fresh.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    let mut held = super::copied(&vault.held);
    let mut log = Vec::new();
    held.logs.retain(|(kept, entries)| {
        if *kept == account {
            log.clone_from(entries);
        }
        *kept != account
    });
    for (kept, entries) in &mut held.logs {
        if *kept == root {
            entries.push(KeyringEntry {
                bytes: encoded(&invite, Entry::encode),
                recipients: Vec::new(),
            });
        }
    }
    let mut outcomes = [false; 2];
    for (stopped, outcome) in outcomes.iter_mut().enumerate() {
        let mut owning = Sealing::load(&vault.owner.seed, "owner", super::copied(&held))?;
        let waited = owning
            .seal((TABLE, "unread"), super::FIELD, b"before")
            .err();
        if stopped == 1 {
            owning.answer(vec![outrun(&account, 0)]);
        } else {
            let read: Vec<(usize, &KeyringEntry)> = log.iter().enumerate().collect();
            owning.answer(vec![answered(&account, log.len(), &read)]);
        }
        let verified = owning.log((TABLE, "unread")).len();
        let refusal = owning.seal((TABLE, "unread"), super::FIELD, b"after").err();
        let mut stops: Vec<Digest> = owning.kept().stops.iter().map(|stop| stop.root).collect();
        stops.sort_unstable();
        let mut both = vec![account, root];
        both.sort_unstable();
        let unverified = Some("verified keyring");
        *outcome = waited.as_deref() == unverified
            && if stopped == 1 {
                verified == 0 && refusal.as_deref() == Some("unsuited") && stops == both
            } else {
                verified == whole && refusal.is_none() && stops.is_empty()
            };
    }
    Ok(outcomes)
}

/// docs/spec/sync/keys.yaml, Condition, Held: a store that holds a stop under a root and is
/// handed a split under it, and one that holds a split and is handed a stop. Whether each keep is
/// refused and writes nothing, where a store that takes both holds a keyring in two conditions;
/// whether a store that holds neither is refused the two in one keep; and whether a keep that
/// ends the split it holds and stops that root is taken, the stop alone held after it.
fn exclusive(dir: &Path) -> Result<[bool; 4], String> {
    let root = [111; 32];
    let stop = KeyringStop { root, suite: 3 };
    let split = KeyringSplit {
        root,
        apart: vec![[112; 32]],
    };
    let stops = || KeyringsHeld {
        stops: vec![stop],
        ..KeyringsHeld::default()
    };
    let splits = || KeyringsHeld {
        splits: vec![split.clone()],
        ..KeyringsHeld::default()
    };
    let held = |store: &storage::EmbeddedStore| {
        store
            .keyrings()
            .held("bench")
            .map(|held| (held.stops, held.splits))
            .map_err(|error| error.to_string())
    };
    let stopped = super::keyed(dir, "scale-sealer-exclusive-stop", &stops())?;
    let unsplit = stopped.keyrings().keep("bench", &splits()).is_err()
        && held(&stopped)? == (vec![stop], Vec::new());
    let parted = super::keyed(dir, "scale-sealer-exclusive-split", &splits())?;
    let unstopped = parted.keyrings().keep("bench", &stops()).is_err()
        && held(&parted)? == (Vec::new(), vec![split.clone()]);
    let ended = KeyringsHeld {
        unsplit: vec![root],
        ..stops()
    };
    let moved = parted.keyrings().keep("bench", &ended).is_ok()
        && held(&parted)? == (vec![stop], Vec::new());
    let neither = super::keyed(dir, "scale-sealer-exclusive", &KeyringsHeld::default())?;
    let both = KeyringsHeld {
        splits: vec![split],
        ..stops()
    };
    let refused = neither.keyrings().keep("bench", &both).is_err()
        && held(&neither)? == (Vec::new(), Vec::new());
    Ok([unsplit, unstopped, refused, moved])
}

#[expect(clippy::too_many_lines, reason = "one gate after another")]
pub(super) fn conditions(dir: &Path) -> Result<[(&'static str, u64); 33], String> {
    let unrooted = unrooted()?;
    let unagreed = unagreed()?;
    let reparted = reparted(dir)?;
    let reraised = reraised(dir)?;
    let reagreed = reagreed(dir)?;
    let unordered = unordered()?;
    let ungrown = ungrown()?;
    let unappended = unappended()?;
    let unreplaced = unreplaced()?;
    let outlasted = outlasted()?;
    let awaited = awaited()?;
    let followed = followed()?;
    let unread = unread()?;
    let exclusive = exclusive(dir)?;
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
        (
            "account log answered an entry apart below its kept tip beside an entry of an undeclared suite at its length is split, in either order",
            u64::from(unordered[0]),
        ),
        (
            "account log answered an entry at its length beside one of an undeclared suite past it stops, in either order",
            u64::from(unordered[1]),
        ),
        (
            "account log answered its kept tip beside two entries at its length, one of an undeclared suite, is neither stopped nor split, in either order",
            u64::from(unordered[2]),
        ),
        (
            "audience keyring answered a verified entry at its length is one entry longer",
            u64::from(ungrown[0]),
        ),
        (
            "audience keyring stopped at an undeclared suite and answered a verified entry in the stop's place is no longer",
            u64::from(ungrown[1]),
        ),
        (
            "audience keyring answered in order an append its device signed takes the entry and keeps it",
            u64::from(unappended[0]),
        ),
        (
            "audience keyring stopped at an undeclared suite and then answered in order an append its device signed takes no entry and keeps none",
            u64::from(unappended[1]),
        ),
        (
            "account keyring answered in order the root its device signed is held and kept",
            u64::from(unreplaced[0]),
        ),
        (
            "account keyring stopped at an undeclared suite in its root's place and then answered in order the root its device signed stays stopped, keeps no entry and is refused unsuited",
            u64::from(unreplaced[1]),
        ),
        (
            "audience keyring answered in order a removal its device signed verifies it, pays it and keeps its generation's wrap",
            u64::from(outlasted[0]),
        ),
        (
            "audience keyring answered in order a removal its device signed, and then stopped past it in the same answer, verifies it, pays it and keeps its generation's wrap as one not stopped does",
            u64::from(outlasted[1]),
        ),
        (
            "audience keyring stopped past a removal its device signed, and then answered it in order in the same answer, verifies it, pays it and keeps its generation's wrap as one not stopped does",
            u64::from(outlasted[2]),
        ),
        (
            "audience keyring answered in order a removal its device signed, its log waiting on an account's, verifies it, pays it and keeps its generation's wrap once that log is answered",
            u64::from(awaited[0]),
        ),
        (
            "audience keyring answered in order a removal its device signed and then stopped past it, its log waiting on an account's, verifies it, pays it and keeps its generation's wrap once that log is answered",
            u64::from(awaited[1]),
        ),
        (
            "audience keyring read a removal its device signed with another device's entry past it, and then answered that append, verifies it, pays it and keeps its generation's wrap as one answered first does",
            u64::from(followed[0]),
        ),
        (
            "audience keyring read a removal its device signed with another device's entry past it and stopped past both, and then answered that append, verifies it, pays it and keeps its generation's wrap as one answered first does",
            u64::from(followed[1]),
        ),
        (
            "audience whose log waits on a member's account log verifies and seals offline once that log is answered",
            u64::from(unread[0]),
        ),
        (
            "audience whose log waits on a member's account log stops, and is refused its seal unsuited, once that log is answered an entry of an undeclared suite in its first place",
            u64::from(unread[1]),
        ),
        (
            "store that holds a stop under a root refuses a split under it and writes nothing",
            u64::from(exclusive[0]),
        ),
        (
            "store that holds a split under a root refuses a stop under it and writes nothing",
            u64::from(exclusive[1]),
        ),
        (
            "store handed a stop and a split under one root in one keep refuses them and writes nothing",
            u64::from(exclusive[2]),
        ),
        (
            "store handed the end of the split it holds and a stop under that root holds the stop alone",
            u64::from(exclusive[3]),
        ),
    ])
}
