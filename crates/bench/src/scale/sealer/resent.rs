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
