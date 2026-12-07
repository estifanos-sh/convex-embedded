//! The `sealer` row's own sender records across an open that holds their audience's log
//! unverified: sent again from the bytes the store held, as at an open that verifies it, and not
//! again once an answer lets the log verify (docs/spec/sync/keys.yaml, Ordered).

use seal::Entropy;
use seal::layout::Entry;
use storage::KeyringsHeld;
use value::{Hex, Value};

use super::{Account, FIELD, TABLE, audience, copied, encoded, fail, number};
use kernel::Sealing;

fn sends(writer: &mut Sealing) -> u64 {
    u64::from(writer.appends().iter().any(|append| {
        matches!(append.args.get("senders"), Some(Value::Array(senders)) if !senders.is_empty())
    }))
}

/// Whether a writer's unsent sender record was sent at an open that held its audience's member
/// account log, at one that did not, and again once that log was answered.
fn resent() -> Result<(u64, u64, u64), String> {
    let mut entropy = Entropy::new([20; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let other = Account::new(&mut entropy, "other").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    other.held(&mut entropy, false, &mut held).map_err(fail)?;
    audience(&mut entropy, "resent", &owner, &[&other], &mut held).map_err(fail)?;
    held.senders.clear();
    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    writer.seal((TABLE, "resent"), FIELD, &Value::Null.encode())?;
    let kept = writer.kept();
    let mut reopened = copied(&held);
    reopened.senders.extend(kept.senders);
    reopened.unsent.extend(kept.unsent);
    let mut verified = copied(&reopened);
    verified.unsent.clone_from(&reopened.unsent);
    let whole = sends(&mut Sealing::load(&owner.seed, "owner", verified)?);
    let account = other.root().map_err(fail)?;
    reopened.logs.retain(|(root, _)| *root != account);
    let mut writer = Sealing::load(&owner.seed, "owner", reopened)?;
    let unverified = sends(&mut writer);
    let entries = other
        .log
        .iter()
        .enumerate()
        .map(|(at, entry)| {
            let mut held = value::Object::with_capacity(2);
            held.insert("at", number(at));
            held.insert("bytes", Value::Bytes(encoded(entry, Entry::encode)));
            Value::Object(held)
        })
        .collect();
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(other.log.len()));
    answer.insert("entries", Value::Array(entries));
    writer.answer(vec![remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(&account)),
        result: Ok(Value::Object(answer)),
    }]);
    let answered = sends(&mut writer);
    Ok((whole, unverified, answered))
}

/// The newest commit sequence a push may hold once a sender record is filed, once its append is
/// answered, and at a reopen that holds it unanswered.
type Withheld = (Option<u64>, Option<u64>, Option<u64>);

/// docs/spec/sync/keys.yaml, Ordered: the pushes a sender record's append goes ahead of. A seal
/// files one, the commit after queues its push at 5: every record from it on waits (the newest a
/// push may hold is 4) until the append is answered, and a reopen that finds one unanswered
/// pushes nothing (0) until it is.
pub(super) fn ordered() -> Result<Withheld, String> {
    let mut entropy = Entropy::new([21; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    audience(&mut entropy, "ordered", &owner, &[], &mut held).map_err(fail)?;
    held.senders.clear();
    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    writer.seal((TABLE, "ordered"), FIELD, &Value::Null.encode())?;
    writer.bind(5);
    let sealed = writer.withheld();
    let kept = writer.kept();
    let answers = writer
        .appends()
        .into_iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: Ok(Value::Null),
        })
        .collect();
    writer.answer(answers);
    let answered = writer.withheld();
    let mut reopened = copied(&held);
    reopened.senders.extend(kept.senders);
    reopened.unsent.extend(kept.unsent);
    let reopened = Sealing::load(&owner.seed, "owner", reopened)?.withheld();
    Ok((sealed, answered, reopened))
}

/// docs/spec/sync/keys.yaml, Ordered: a reopen whose keys do not load holds every push behind the
/// sender record its store keeps unanswered, appends that record again from its kept bytes with no
/// key, and lets the pushes go on that append's answer: whether it held, the appends it sent, and
/// whether the answer ended the hold and the store let the record go.
pub(super) fn unloaded(dir: &std::path::Path) -> Result<(bool, usize, bool), String> {
    let mut entropy = Entropy::new([22; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    audience(&mut entropy, "unloaded", &owner, &[], &mut held).map_err(fail)?;
    held.senders.clear();
    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    writer.seal((TABLE, "unloaded"), FIELD, &Value::Null.encode())?;
    let kept = writer.kept();
    let store = super::blank(dir, "scale-sealer-unloaded").map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep(
            "owner",
            &KeyringsHeld {
                senders: kept.senders,
                unsent: kept.unsent,
                ..KeyringsHeld::default()
            },
        )
        .map_err(|error| error.to_string())?;
    let mut reopened = kernel::Resent::open(&store, "owner").map_err(|error| error.to_string())?;
    let holding = reopened.holds();
    let appends = reopened.appends();
    let answers: Vec<remote::KeyringAnswer> = appends
        .iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: Ok(Value::Null),
        })
        .collect();
    let released = reopened
        .answered(&store, &answers)
        .map_err(|error| error.to_string())?;
    let let_go = !store
        .keyrings()
        .unsent("owner")
        .map_err(|error| error.to_string())?;
    Ok((
        holding,
        appends.len(),
        released && !reopened.holds() && let_go,
    ))
}

/// The own sender records' gate and counted line, and whether it holds.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let (whole, unverified, answered) = resent()?;
    let held = whole == 1 && unverified == 1 && answered == 0;
    lines.push(super::super::gate(
        "sealer: an own sender record across an open that held its log unverified",
        "resent",
        "records",
        (1, 1),
        (unverified, answered),
        "= 1 at the open, 0 again once the log verifies",
        held,
    ));
    lines.push(format!(
        "sealer: own sender record at open: sent with its log held {whole}; with a member's account log missing {unverified}; again once that log was answered {answered}"
    ));
    Ok(held)
}
