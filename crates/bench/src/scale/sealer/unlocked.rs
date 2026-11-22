//! The `sealer` row's `_embedded/keys` acts, driven through the keys as the module's mutations
//! drive them: a locked device joining by its account's link code, the shown recovery code
//! confirmed, and the current device removing itself, each at an account of `n` and `10n` devices,
//! counted by what the device appended and asked of its slots; and that no append carries the
//! code it was typed (docs/spec/sync/keys.yaml, Unlock, Leave).

use seal::layout::{Entry, Kind, Op, Wrap};
use seal::{Code, Device, Entropy};
use storage::KeyringsHeld;
use value::{Hex, Value};

use super::{Account, Deployment, copied, encoded, fail};
use kernel::Sealing;

#[derive(Default, Clone, Copy)]
struct Acted {
    entries: u64,
    wraps: u64,
    bytes: u64,
    appends: u64,
    empties: u64,
    /// Whether the act ended as its call does: the device unlocked, the code gone, or the device
    /// let go.
    ended: u64,
    /// Appends whose bytes hold the code typed, which no append may.
    quoted: u64,
}

fn count(appends: &[remote::KeyringAppend], code: Option<&[u8]>, acted: &mut Acted) {
    for append in appends {
        let args = Value::Object(append.args.clone()).encode();
        acted.appends += 1;
        acted.bytes += u64::try_from(args.len()).unwrap_or(u64::MAX);
        if let Some(Value::Array(entries)) = append.args.get("entries") {
            acted.entries += u64::try_from(entries.len()).unwrap_or(u64::MAX);
        }
        if let Some(Value::Array(wraps)) = append.args.get("wraps") {
            acted.wraps += u64::try_from(wraps.len()).unwrap_or(u64::MAX);
        }
        acted.quoted += u64::from(
            code.is_some_and(|code| args.windows(code.len()).any(|window| window == code)),
        );
    }
}

/// The deployment's log of `account` as a store holds it.
fn deployed(entropy: &mut Entropy, account: &Account) -> Result<Deployment, String> {
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let (root, entries) = held.logs.pop().ok_or("an account not held")?;
    Ok(Deployment { root, entries })
}

/// Each append `keys` signed, ordered by `deployment`, and the log read back.
fn ordered(deployment: &mut Deployment, keys: &mut Sealing, appends: Vec<remote::KeyringAppend>) {
    let answers = appends
        .into_iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: deployment.append(&append.args),
        })
        .collect();
    keys.answer(answers);
    deployment.served(keys);
}

/// The deployment's log once `append`, an account's root record, is ordered.
fn rooted(append: &remote::KeyringAppend) -> Result<Deployment, String> {
    let root = super::linked::entries(append)?
        .first()
        .ok_or("a root record with no root")?
        .digest()
        .map_err(fail)?;
    let Some(Value::Array(entries)) = append.args.get("entries") else {
        return Err("an append with no entries".to_owned());
    };
    let (Some(Value::Bytes(first)), Some(rest)) = (entries.first(), entries.get(1..)) else {
        return Err("a root record with no root".to_owned());
    };
    let mut deployment = Deployment {
        root,
        entries: vec![storage::KeyringEntry {
            bytes: first.clone(),
            recipients: Vec::new(),
        }],
    };
    let mut args = append.args.clone();
    args.insert("entries", Value::Array(rest.to_vec()));
    deployment.append(&args)?;
    Ok(deployment)
}

/// A fresh device of `account`'s user joining by its link code: locked, then unlocked.
fn join(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let root = account.root().map_err(fail)?;
    let Some(Op::Linked { key, nonce, sealed }) = account
        .log
        .iter()
        .rev()
        .map(|entry| &entry.body.op)
        .find(|op| matches!(op, Op::Linked { .. }))
    else {
        return Err("an account with no link".to_owned());
    };
    let code = Code::open(&root, &account.key, key, nonce, sealed).map_err(fail)?;
    let link = code.member(&root, Kind::Link).map_err(fail)?;
    let wrap = seal::wrap(entropy, &root, link.holder().public(), &account.key).map_err(fail)?;
    let mut deployment = deployed(entropy, &account)?;
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let seed = entropy.draw();
    let mut keys = Sealing::load(&seed, "owner", copied(&held))?;
    keys.found(&[root]);
    deployment.served(&mut keys);
    if keys.state().is_none_or(|(unlocked, ..)| unlocked) {
        return Err("a fresh device not locked".to_owned());
    }
    let text = code.text();
    let mut acted = Acted::default();
    if keys.unlock(&text)? {
        return Err("a join that waited on no wrap".to_owned());
    }
    let asked = format!("link:{}", Hex::encode(&root));
    if !keys.reads().contains_key(&asked) {
        return Err("a join that read no link wrap".to_owned());
    }
    let mut answer = value::Object::with_capacity(3);
    answer.insert("key", Value::String(Hex::encode(account.key.id())));
    answer.insert("recipient", Value::Bytes(link.holder().public().to_vec()));
    answer.insert("bytes", Value::Bytes(encoded(&wrap, Wrap::encode)));
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: asked,
        result: Ok(Value::Object(answer)),
    }]);
    keys.unlock(&text)?;
    let appends = keys.appends();
    count(&appends, Some(code.bytes()), &mut acted);
    for append in &appends {
        let args = Value::Object(append.args.clone()).encode();
        acted.quoted += u64::from(
            args.windows(text.len())
                .any(|window| window == text.as_bytes()),
        );
    }
    ordered(&mut deployment, &mut keys, appends);
    acted.ended =
        u64::from(keys.unlock(&text)? && keys.state().is_some_and(|(unlocked, ..)| unlocked));
    Ok(acted)
}

/// The first device of an account showing the recovery code it minted, then that code typed back,
/// its log `others` `Pin`s longer.
fn confirm(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let seed = entropy.draw();
    let mut keys = Sealing::load(&seed, "solo", KeyringsHeld::default())?;
    let code = Code::fresh(entropy);
    keys.root_with(*code.bytes())?;
    let appends = keys.appends();
    let append = appends.first().ok_or("no account root appended")?;
    let mut deployment = rooted(append)?;
    let root = deployment.root;
    keys.answer(vec![remote::KeyringAnswer::Appended {
        id: append.id,
        result: deployment.answer(),
    }]);
    let device = Device::new(&seed).map_err(fail)?;
    for _ in 0..others {
        let pin = Entry::signed(
            &device,
            deployment.head()?,
            Op::Pin {
                root: entropy.draw(),
            },
        )
        .map_err(fail)?;
        deployment.entries.push(storage::KeyringEntry {
            bytes: encoded(&pin, Entry::encode),
            recipients: Vec::new(),
        });
    }
    deployment.served(&mut keys);
    if keys.slot() != Some("show") {
        return Err("a minting device that reads no recovery slot".to_owned());
    }
    keys.slotted(&root, Some(*code.bytes()));
    let shown = keys
        .state()
        .and_then(|(_, _, recovery, _)| recovery)
        .ok_or("no recovery code shown")?;
    let mut acted = Acted::default();
    let text = code.text();
    let waited = !keys.unlock(&text)?;
    if keys.slot() == Some("forget") {
        acted.empties += 1;
    }
    count(&keys.appends(), Some(code.bytes()), &mut acted);
    keys.forgot();
    acted.ended = u64::from(
        waited
            && shown == text
            && keys.unlock(&text)?
            && keys
                .state()
                .is_some_and(|(_, _, recovery, _)| recovery.is_none()),
    );
    Ok(acted)
}

/// The current device of an account of `others + 1` devices removing itself.
fn leave(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let mut deployment = deployed(entropy, &account)?;
    let mut held = KeyringsHeld::default();
    account.held(entropy, true, &mut held).map_err(fail)?;
    let mut keys = Sealing::load(&account.seed, "owner", held)?;
    deployment.served(&mut keys);
    if !keys.state().is_some_and(|(unlocked, ..)| unlocked) {
        return Err("an account's device not unlocked".to_owned());
    }
    let own = Hex::encode(&Device::new(&account.seed).map_err(fail)?.key());
    let mut acted = Acted::default();
    if keys.leave(&own)? {
        return Err("a removal that appended nothing".to_owned());
    }
    let appends = keys.appends();
    count(&appends, None, &mut acted);
    let removes_self = appends.iter().all(|append| {
        super::linked::entries(append).is_ok_and(|entries| {
            matches!(entries.as_slice(), [Entry { body, .. }] if matches!(&body.op, Op::Remove { member } if Hex::encode(&member.key) == own))
        })
    });
    ordered(&mut deployment, &mut keys, appends);
    let waited = !keys.leave(&own)?;
    if keys.slot() == Some("leave") {
        acted.empties += 2;
    }
    keys.left();
    acted.ended = u64::from(removes_self && waited && keys.leave(&own)?);
    Ok(acted)
}

/// The acts' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut entropy = Entropy::new([23; 32]);
    let mut pass = true;
    for (name, act, bound) in [
        (
            "link a device",
            join as fn(&mut Entropy, usize) -> Result<Acted, String>,
            "flat: the link's Add, the link's Remove, the next Linked, the Labeled, 2 wraps",
        ),
        ("confirm recovery", confirm, "flat: 0 appends, 1 empty"),
        (
            "remove the current device",
            leave,
            "flat: its own Remove, 2 empties",
        ),
    ] {
        let at = act(&mut entropy, 1)?;
        let at_m = act(&mut entropy, 10)?;
        for (unit, n, m) in [
            ("entries", at.entries, at_m.entries),
            ("wraps", at.wraps, at_m.wraps),
            ("bytes", at.bytes, at_m.bytes),
            ("appends", at.appends, at_m.appends),
            ("empties", at.empties, at_m.empties),
        ] {
            let held = n == m && at.ended == 1 && at_m.ended == 1;
            pass &= held;
            lines.push(super::super::gate(
                format!("sealer: keys, {name}"),
                unit,
                "devices",
                (2, 11),
                (n, m),
                bound,
                held,
            ));
        }
        let quoted = at.quoted + at_m.quoted;
        pass &= quoted == 0;
        lines.push(super::super::gate(
            format!("sealer: keys, {name}, code sent"),
            "appends",
            "devices",
            (2, 11),
            (at.quoted, at_m.quoted),
            "= 0: no append carries the code typed",
            quoted == 0,
        ));
        lines.push(format!(
            "sealer: keys, {name}: at 2 devices {} entries, {} wraps, {} bytes in {} appends, {} empties, ended {}; at 11 devices {} entries, {} wraps, {} bytes in {} appends, {} empties, ended {}",
            at.entries, at.wraps, at.bytes, at.appends, at.empties, at.ended,
            at_m.entries, at_m.wraps, at_m.bytes, at_m.appends, at_m.empties, at_m.ended,
        ));
    }
    Ok(pass)
}
