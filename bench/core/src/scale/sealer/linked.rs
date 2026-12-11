//! The `sealer` row's links: the account root a first device appends, its link shown from its log
//! and its label opened; the link a device owes when its log holds none it shows; and the link a
//! device's removal replaces, each counted by what the device signed and appended
//! (docs/spec/sync/keys.yaml, Linked, Labeled); and the `Remove` a device of the account a room's
//! proof convicts is owed, appended with no call, once (Leave).

use seal::layout::{Entry, Kind, Member, Op, Wrap};
use seal::{Code, Device, Entropy, Held, KEY_ID, Log, Recipient};
use storage::{KeyringEntry, KeyringsHeld};
use value::{Digest, Hex, Reader, Value};

use super::{Account, copied, decoded, encoded, fail, head};
use kernel::Sealing;

/// No account but the one verified: an account log's rules read nothing held.
struct Nothing;

impl Held for Nothing {
    fn account(&self, _: &Digest) -> Option<&Log> {
        None
    }

    fn recipients(&self, _: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        None
    }

    fn anchored(&self, _: &Digest) -> Option<&Log> {
        None
    }

    fn holders(&self, _: &[u8; 32]) -> Vec<Digest> {
        Vec::new()
    }

    fn read(&self, _: &Digest) -> bool {
        true
    }
}

#[derive(Default)]
struct Linked {
    entries: u64,
    wraps: u64,
    bytes: u64,
    /// The first device's link opened from its root record, deriving its member, and the device
    /// showing that code once the deployment answered the root.
    shown: u64,
    labeled: u64,
    /// The recovery members the first device's root record adds, and those its key is wrapped to.
    recovery: u64,
    /// The entries a device appends when its log holds no link, a link deriving another member,
    /// and a link it shows.
    owed: u64,
    sabotaged: u64,
    kept: u64,
    /// The entries a device appends when its link added its device and was never removed, and
    /// when a `Reset` no `Key` followed holds it; and whether its log takes a `Linked` there.
    spent: u64,
    unkeyed: u64,
    relinked: u64,
    /// A removal's record: its ops in order, the removed link no member after it, and the next
    /// link sealed under the generation the removal made.
    ordered: u64,
    /// The `Remove`s of a convicted device of the account a turn appended with no call, and those
    /// the next turn appended while the first was unanswered.
    convicted: u64,
    reconvicted: u64,
}

pub(super) fn entries(append: &remote::KeyringAppend) -> Result<Vec<Entry>, String> {
    let Some(Value::Array(entries)) = append.args.get("entries") else {
        return Err("an append with no entries".to_owned());
    };
    entries
        .iter()
        .map(|bytes| match bytes {
            Value::Bytes(bytes) => decoded(bytes),
            _ => Err("an entry that is not bytes".to_owned()),
        })
        .collect()
}

/// The wrap an append makes to `member`.
pub(super) fn wrap_to(append: &remote::KeyringAppend, member: &[u8; 32]) -> Result<Wrap, String> {
    let Some(Value::Array(wraps)) = append.args.get("wraps") else {
        return Err("an append with no wraps".to_owned());
    };
    let named = Hex::encode(member);
    let bytes = wraps
        .iter()
        .find_map(|wrap| {
            (wrap.get("member").and_then(Value::as_str) == Some(named.as_str()))
                .then(|| match wrap.get("bytes") {
                    Some(Value::Bytes(bytes)) => Some(bytes.clone()),
                    _ => None,
                })
                .flatten()
        })
        .ok_or("no wrap to the member")?;
    Wrap::decode(&mut Reader::new(&bytes)).map_err(|_| "a wrap's layout".to_owned())
}

fn first(entropy: &mut Entropy, linked: &mut Linked) -> Result<(), String> {
    let seed: Digest = entropy.draw();
    let device = Device::new(&seed).map_err(fail)?;
    let mut keys = Sealing::load(&seed, "solo", KeyringsHeld::default())?;
    keys.root()?;
    let appends = keys.appends();
    let append = appends.first().ok_or("no account root appended")?;
    let log = entries(append)?;
    linked.entries = u64::try_from(log.len()).unwrap_or(u64::MAX);
    if let Some(Value::Array(wraps)) = append.args.get("wraps") {
        linked.wraps = u64::try_from(wraps.len()).unwrap_or(u64::MAX);
    }
    linked.bytes =
        u64::try_from(Value::Object(append.args.clone()).encode().len()).unwrap_or(u64::MAX);
    let verified = Log::verify(&log, &Nothing).map_err(fail)?;
    let root = *verified.root();
    let rescuers: Vec<[u8; 32]> = verified
        .members()
        .filter(|member| member.kind == Kind::Recovery)
        .map(|member| member.key)
        .collect();
    linked.recovery = u64::try_from(rescuers.len()).unwrap_or(u64::MAX)
        + u64::try_from(
            rescuers
                .iter()
                .filter(|rescuer| wrap_to(append, rescuer).is_ok())
                .count(),
        )
        .unwrap_or(u64::MAX);
    let (key, _) = verified
        .unwrap(device.holder(), &wrap_to(append, &device.key())?)
        .map_err(fail)?;
    let code = verified
        .coded()
        .and_then(|coded| Code::open(&root, &key, &coded.key, &coded.nonce, &coded.sealed).ok());
    linked.labeled = u64::from(verified.label(&device.key()).is_some_and(|label| {
        seal::unlabel(&root, &key, &device.key(), &label.nonce, &label.sealed)
            .is_ok_and(|text| text == "Bench")
    }));
    keys.answer(vec![remote::KeyringAnswer::Appended {
        id: append.id,
        result: head(append).map_err(remote::KeyringRefusal::plain),
    }]);
    linked.shown = u64::from(code.is_some_and(|code| keys.shown() == Some(*code.bytes())));
    Ok(())
}

/// The entries a device of `account` appends for its link, its own log's last entry replaced by
/// `tail`.
fn owed(entropy: &mut Entropy, account: &Account, tail: &[Entry]) -> Result<u64, String> {
    let mut held = KeyringsHeld::default();
    account.held(entropy, true, &mut held).map_err(fail)?;
    let (_, log) = held.logs.first_mut().ok_or("an account not held")?;
    log.pop();
    log.extend(tail.iter().map(|entry| KeyringEntry {
        bytes: encoded(entry, Entry::encode),
        recipients: Vec::new(),
    }));
    let mut keys = Sealing::load(&account.seed, "owner", copied(&held))?;
    keys.relink()?;
    keys.appends()
        .iter()
        .map(|append| entries(append).map(|entries| entries.len()))
        .sum::<Result<usize, String>>()
        .map(|count| u64::try_from(count).unwrap_or(u64::MAX))
}

fn owing(entropy: &mut Entropy, linked: &mut Linked) -> Result<(), String> {
    let account = Account::new(entropy, "owner").map_err(fail)?;
    let root = account.root().map_err(fail)?;
    linked.owed = owed(entropy, &account, &[])?;
    let other = Device::new(&entropy.draw()).map_err(fail)?;
    let other_public = other.holder().published().clone();
    let other = other.key();
    let (nonce, sealed) = Code::fresh(entropy)
        .seal(entropy, &root, &account.key, &other)
        .map_err(fail)?;
    let prev = account
        .log
        .get(account.log.len() - 2)
        .ok_or("an account of one entry")?
        .digest()
        .map_err(fail)?;
    let sabotage = Entry::signed(
        &account.device,
        prev,
        None,
        Op::Linked {
            key: other,
            nonce,
            sealed,
            public: other_public,
        },
    )
    .map_err(fail)?;
    linked.sabotaged = owed(entropy, &account, &[sabotage])?;
    let last = account
        .log
        .last()
        .cloned()
        .ok_or("an account with no link")?;
    linked.kept = owed(entropy, &account, std::slice::from_ref(&last))?;
    Ok(())
}

fn tip(log: &[Entry]) -> Result<Digest, String> {
    log.last().ok_or("an empty log")?.digest().map_err(fail)
}

/// A link that added its device with no `Remove` after it, and a `Reset` no `Key` followed: the
/// first owes a fresh link, the second none, and its log refuses a `Linked` before the `Key`.
fn spent(entropy: &mut Entropy, linked: &mut Linked) -> Result<(), String> {
    let account = Account::new(entropy, "owner").map_err(fail)?;
    let root = account.root().map_err(fail)?;
    let Some(Op::Linked {
        key, nonce, sealed, ..
    }) = account.log.last().map(|entry| &entry.body.op)
    else {
        return Err("an account with no link".to_owned());
    };
    let code = Code::open(&root, &account.key, key, nonce, sealed).map_err(fail)?;
    let link = code.member(&root, Kind::Link).map_err(fail)?;
    let added = Device::new(&entropy.draw()).map_err(fail)?;
    let add = Entry::signed(
        &link,
        tip(&account.log)?,
        None,
        Op::Add {
            member: Member {
                kind: Kind::Device,
                key: added.key(),
            },
            recipient: None,
            via: Vec::new(),
            public: Some(added.holder().published().clone()),
        },
    )
    .map_err(fail)?;
    let mut log = account.log.clone();
    log.push(add);
    linked.spent = owed(
        entropy,
        &account,
        log.get(log.len() - 2..).unwrap_or_default(),
    )?;

    let recovery = Device::new(&entropy.draw()).map_err(fail)?;
    let mut log = account.log.clone();
    let recovered = Entry::signed(
        &account.device,
        tip(&log)?,
        None,
        Op::Add {
            member: Member {
                kind: Kind::Recovery,
                key: recovery.key(),
            },
            recipient: None,
            via: Vec::new(),
            public: Some(recovery.holder().published().clone()),
        },
    )
    .map_err(fail)?;
    log.push(recovered);
    let reset = Entry::signed(
        &recovery,
        tip(&log)?,
        None,
        Op::Reset {
            keep: account.device.key(),
            public: account.device.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    log.push(reset);
    let held = account.log.len() - 1;
    linked.unkeyed = owed(entropy, &account, log.get(held..).unwrap_or_default())?;
    let fresh = Device::new(&entropy.draw()).map_err(fail)?;
    let fresh_public = fresh.holder().published().clone();
    let fresh = fresh.key();
    let (nonce, sealed) = Code::fresh(entropy)
        .seal(entropy, &root, &account.key, &fresh)
        .map_err(fail)?;
    log.push(
        Entry::signed(
            &account.device,
            tip(&log)?,
            None,
            Op::Linked {
                key: fresh,
                nonce,
                sealed,
                public: fresh_public,
            },
        )
        .map_err(fail)?,
    );
    linked.relinked = u64::from(Log::verify(&log, &Nothing).is_ok());
    Ok(())
}

fn removal(entropy: &mut Entropy, linked: &mut Linked) -> Result<(), String> {
    let account = Account::with(entropy, "owner", 1).map_err(fail)?;
    let [(_, gone)] = account.others.as_slice() else {
        return Err("an account of two devices".to_owned());
    };
    let mut held = KeyringsHeld::default();
    account.held(entropy, true, &mut held).map_err(fail)?;
    let mut keys = Sealing::load(&account.seed, "owner", held)?;
    keys.revoke(&gone.key())?;
    let appends = keys.appends();
    let append = appends.first().ok_or("no removal appended")?;
    let record = entries(append)?;
    let held_link = account.link().ok_or("an account with no link")?;
    let ops = matches!(
        record.iter().map(|entry| &entry.body.op).collect::<Vec<_>>().as_slice(),
        [
            Op::Remove { member: removed },
            Op::Remove { member: link },
            Op::Key { .. },
            Op::Linked { .. },
        ] if removed.key == gone.key() && link.kind == Kind::Link && link.key == held_link
    );
    let mut log = account.log.clone();
    log.extend(record);
    linked.ordered = u64::from(
        ops && Log::verify(&log, &Nothing).is_ok_and(|verified| {
            verified.members().all(|member| member.key != held_link)
                && verified.coded().map(|coded| coded.generation) == verified.newest()
        }),
    );
    Ok(())
}

/// docs/spec/sync/keys.yaml, Leave: a room's proof convicts the account's other device; the
/// rooms hand it to the keys, and the next turn appends its `Remove` with no call, once.
fn convicted(entropy: &mut Entropy, linked: &mut Linked) -> Result<(), String> {
    let account = Account::with(entropy, "owner", 1).map_err(fail)?;
    let [(_, gone)] = account.others.as_slice() else {
        return Err("an account of two devices".to_owned());
    };
    let mut held = KeyringsHeld::default();
    account.held(entropy, true, &mut held).map_err(fail)?;
    let mut keys = Sealing::load(&account.seed, "owner", held)?;
    let dir = std::env::temp_dir().join("device-harness");
    let store = super::blank(&dir, "scale-sealer-convicted").map_err(|error| error.to_string())?;
    let removes = |appends: &[remote::KeyringAppend]| -> Result<u64, String> {
        let mut count = 0;
        for append in appends {
            count += u64::try_from(
                entries(append)?
                    .iter()
                    .filter(|entry| {
                        matches!(&entry.body.op, Op::Remove { member } if member.kind == Kind::Device && member.key == gone.key())
                    })
                    .count(),
            )
            .unwrap_or(u64::MAX);
        }
        Ok(count)
    };
    keys.convicted(&[gone.key()]);
    keys.turn(&store)?;
    linked.convicted = removes(&keys.appends())?;
    keys.convicted(&[gone.key()]);
    keys.turn(&store)?;
    linked.reconvicted = removes(&keys.appends())?;
    Ok(())
}

/// The links' gates and counted lines, and whether they hold.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut entropy = Entropy::new([16; 32]);
    let mut linked = Linked::default();
    first(&mut entropy, &mut linked)?;
    owing(&mut entropy, &mut linked)?;
    removal(&mut entropy, &mut linked)?;
    spent(&mut entropy, &mut linked)?;
    convicted(&mut entropy, &mut linked)?;
    let mut pass = true;
    for (item, unit, at, bound, held) in [
        (
            "sealer: a first device's root record",
            "entries",
            linked.entries,
            "= 5 (root, recovery, key, link, label), its link shown, its label opened, one recovery member wrapped the key",
            linked.entries == 5 && linked.shown == 1 && linked.labeled == 1 && linked.recovery == 2,
        ),
        (
            "sealer: a link a device owes",
            "entries",
            linked.owed + linked.sabotaged,
            "= 3: 1 with no link, 2 (the remove and the next) for a link deriving another member, 0 for one it shows",
            linked.owed == 1 && linked.sabotaged == 2 && linked.kept == 0,
        ),
        (
            "sealer: a link that added its device, never removed",
            "entries",
            linked.spent,
            "= 2: the remove and the next",
            linked.spent == 2,
        ),
        (
            "sealer: a Linked after a Reset before its Key",
            "taken",
            linked.unkeyed + linked.relinked,
            "= 0: none appended, and the log refuses one",
            linked.unkeyed == 0 && linked.relinked == 0,
        ),
        (
            "sealer: a removal replacing the link the removed device knew",
            "records",
            linked.ordered,
            "= 1: remove, remove the link, key, the next link under that key",
            linked.ordered == 1,
        ),
        (
            "sealer: a device of the account a room's proof convicts",
            "removes",
            linked.convicted + linked.reconvicted,
            "= 1: its Remove appended with no call, once while unanswered",
            linked.convicted == 1 && linked.reconvicted == 0,
        ),
    ] {
        pass &= held;
        lines.push(super::super::gate(
            item.to_owned(),
            unit,
            unit,
            (1, 1),
            (at, at),
            bound,
            held,
        ));
    }
    lines.push(format!(
        "sealer: links: a first device's root record {} entries, {} wraps, {} bytes encoded, its link shown {}, its label opened {}, recovery members and their wraps {}; owed with no link {}, with a link deriving another member {}, with a link it shows {}, with a spent link {}, after an unkeyed Reset {}; a Linked after that Reset taken {}; a removal ordered {}; a convicted device's Remove appended {}, again while unanswered {}",
        linked.entries,
        linked.wraps,
        linked.bytes,
        linked.shown,
        linked.labeled,
        linked.recovery,
        linked.owed,
        linked.sabotaged,
        linked.kept,
        linked.spent,
        linked.unkeyed,
        linked.relinked,
        linked.ordered,
        linked.convicted,
        linked.reconvicted,
    ));
    Ok(pass)
}
