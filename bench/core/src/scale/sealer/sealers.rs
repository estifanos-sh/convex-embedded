//! The `sealer` row's write-only sealers (docs/spec/sync/keys.yaml, Sealer): a kiosk account a
//! staff device added to an audience as its sealer seals records its members open and it does
//! not; a kiosk that pinned no one, or one the staff device never pinned, seals and is added
//! nothing; a removed kiosk's records under the generation keyed past its removal are refused.
//! Each kiosk record draws its own sender key, counted against the floor of one 176-byte sender
//! key (its 80-byte wrap, signer and signature) and one sign.

use seal::layout::{Entry, Kind, Member, Op, Sender, Wrap};
use seal::{Bound, Entropy, Key, Place, Recipient, SealError};
use storage::{KeyringEntry, KeyringSender, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Reader, Value};

use super::{Account, FIELD, TABLE, audience, copied, encoded, fail, records, senders};
use kernel::Sealing;

const ROW: &str = "orgs";
const RECORDS: u64 = 4;

/// An account whose log pins `root` (docs/spec/sync/keys.yaml, Trusted).
fn pin(account: &mut Account, root: Digest) -> Result<(), SealError> {
    let prev = account
        .log
        .last()
        .ok_or(SealError::Malformed("an account with no root"))?
        .digest()?;
    account.log.push(Entry::signed(
        &account.device,
        prev,
        None,
        Op::Pin { root },
    )?);
    Ok(())
}

/// The audience log `held` keeps for `root`, extended by `entries`.
fn extended(held: &mut KeyringsHeld, root: &Digest, entries: &[Entry]) {
    if let Some((_, log)) = held.logs.iter_mut().find(|(each, _)| each == root) {
        log.extend(entries.iter().map(|entry| KeyringEntry {
            bytes: encoded(entry, Entry::encode),
            recipients: Vec::new(),
        }));
    }
}

/// `op`, signed by `by`'s device at the audience tip `log` holds.
fn signed(by: &Account, log: &[Entry], op: Op) -> Result<Entry, SealError> {
    let prev = log
        .last()
        .ok_or(SealError::Malformed("an audience with no root"))?
        .digest()?;
    Entry::signed(&by.device, prev, Some(by.anchor()?), op)
}

fn sealer(account: &Account) -> Result<Member, SealError> {
    Ok(Member {
        kind: Kind::Sealer,
        key: account.root()?,
    })
}

/// Whether `device`'s appends carry an `Add` of a sealer.
fn enrolled(device: &mut Sealing) -> bool {
    device.appends().iter().any(|append| {
        matches!(append.args.get("entries"), Some(Value::Array(entries)) if entries.iter().any(|bytes| {
            let Value::Bytes(bytes) = bytes else { return false };
            Entry::decode(&mut Reader::new(bytes)).is_ok_and(|entry| {
                matches!(entry.body.op, Op::Add { member, .. } if member.kind == Kind::Sealer)
            })
        }))
    })
}

/// `envelope` opened by `device` as a delivery: answered at once when the sender records an
/// earlier page carried hold its key, else after one read of `filed` its first open asked
/// (docs/spec/sync/keys.yaml, Sender).
fn delivered(device: &mut Sealing, envelope: &[u8], filed: &[Value]) -> Result<Vec<u8>, String> {
    match device.open_online((TABLE, ROW), FIELD, envelope) {
        Err(error) if error == "loading" => {
            senders(device, filed);
            device.open_online((TABLE, ROW), FIELD, envelope)
        }
        answered => answered,
    }
}

/// Whether `opened`, a padded plaintext, holds the row's value: the codec value is
/// self-delimiting, read before the padding (docs/spec/fields/sealed.yaml, Padded).
fn visitor(opened: &[u8]) -> bool {
    Value::read(&mut Reader::new(opened))
        .is_ok_and(|value| value == Value::String("visitor".to_owned()))
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one independent check of the row"
)]
struct Sealed {
    opened: u64,
    unopened: u64,
    enrolled: bool,
    unpinned: bool,
    unenrolled: bool,
    refused_after: bool,
    kept_before: bool,
    resealed: bool,
    bytes: u64,
    signs: u64,
}

#[expect(
    clippy::too_many_lines,
    reason = "one kiosk enrolled both ways, its records opened, and its removal"
)]
fn sealed() -> Result<Sealed, String> {
    let mut entropy = Entropy::new([31; 32]);
    let mut staff = Account::new(&mut entropy, "staff").map_err(fail)?;
    let mut kiosk = Account::new(&mut entropy, "kiosk").map_err(fail)?;
    let stray = Account::new(&mut entropy, "stray").map_err(fail)?;
    let staff_root = staff.root().map_err(fail)?;
    let kiosk_root = kiosk.root().map_err(fail)?;
    let stray_root = stray.root().map_err(fail)?;
    pin(&mut kiosk, staff_root).map_err(fail)?;
    pin(&mut staff, kiosk_root).map_err(fail)?;

    let mut held = KeyringsHeld::default();
    staff.held(&mut entropy, true, &mut held).map_err(fail)?;
    kiosk.held(&mut entropy, false, &mut held).map_err(fail)?;
    stray.held(&mut entropy, false, &mut held).map_err(fail)?;
    let (log, key) = audience(&mut entropy, ROW, &staff, &[], &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("an audience with no root")?
        .digest()
        .map_err(fail)?;

    let mut device = Sealing::load(&staff.seed, "staff", copied(&held))?;
    let unenrolled = device.enrol((TABLE, ROW), "stray", stray_root).is_err();
    device.enrol((TABLE, ROW), "kiosk", kiosk_root)?;
    let enrolled = enrolled(&mut device);

    let add = signed(
        &staff,
        &log,
        Op::Add {
            member: sealer(&kiosk).map_err(fail)?,
            recipient: Some(kiosk.public),
            via: Vec::new(),
        },
    )
    .map_err(fail)?;
    let mut added = log;
    added.push(add.clone());
    let stray_add = signed(
        &staff,
        &added,
        Op::Add {
            member: sealer(&stray).map_err(fail)?,
            recipient: Some(stray.public),
            via: Vec::new(),
        },
    )
    .map_err(fail)?;
    added.push(stray_add.clone());
    let mut enrolled_held = copied(&held);
    extended(&mut enrolled_held, &root, &[add, stray_add]);

    let mut kiosk_held = copied(&enrolled_held);
    kiosk_held.wraps.clear();
    kiosk_held.senders.clear();
    kiosk_held.logs.retain(|(each, _)| *each != kiosk_root);
    kiosk
        .held(&mut entropy, true, &mut kiosk_held)
        .map_err(fail)?;
    let mut station = Sealing::load(&kiosk.seed, "kiosk", copied(&kiosk_held))?;
    let plain = Value::String("visitor".to_owned()).encode();
    let mut envelopes = Vec::new();
    for _ in 0..RECORDS {
        envelopes.push(station.seal((TABLE, ROW), FIELD, &plain)?);
    }
    let filed = records(&mut station);
    let bytes: u64 = filed
        .iter()
        .filter_map(|record| match record.get("bytes") {
            Some(Value::Bytes(bytes)) => u64::try_from(bytes.len()).ok(),
            _ => None,
        })
        .sum();
    let signs = u64::try_from(filed.len()).map_err(|_| "a count")?;

    let mut reader = Sealing::load(&staff.seed, "staff", copied(&enrolled_held))?;
    let own = reader.seal((TABLE, ROW), FIELD, &plain)?;
    let opened = envelopes
        .iter()
        .filter(|envelope| {
            delivered(&mut reader, envelope, &filed).is_ok_and(|value| visitor(&value))
        })
        .count();
    let unopened = envelopes
        .iter()
        .chain([&own])
        .filter(|envelope| station.open((TABLE, ROW), FIELD, envelope).is_err())
        .count();

    let mut stray_held = copied(&enrolled_held);
    stray_held.wraps.clear();
    stray_held.senders.clear();
    stray_held.logs.retain(|(each, _)| *each != stray_root);
    stray
        .held(&mut entropy, true, &mut stray_held)
        .map_err(fail)?;
    let mut unpinned_station = Sealing::load(&stray.seed, "stray", stray_held)?;
    let unpinned = unpinned_station.seal((TABLE, ROW), FIELD, &plain).is_err();

    let remove = signed(
        &staff,
        &added,
        Op::Remove {
            member: sealer(&kiosk).map_err(fail)?,
        },
    )
    .map_err(fail)?;
    added.push(remove.clone());
    let fresh = Key::fresh(&mut entropy).map_err(fail)?;
    let holder = fresh.holder().map_err(fail)?;
    let link = seal::link(&mut entropy, &root, &fresh, &key).map_err(fail)?;
    let rekey = signed(
        &staff,
        &added,
        Op::Key {
            id: *fresh.id(),
            recipient: *holder.public(),
            members: seal::committed(&[Recipient {
                member: Member {
                    kind: Kind::Account,
                    key: staff_root,
                },
                recipient: staff.public,
            }])
            .map_err(fail)?,
            prev: Some(link),
        },
    )
    .map_err(fail)?;
    let mut removed_held = copied(&enrolled_held);
    extended(&mut removed_held, &root, &[remove.clone(), rekey.clone()]);
    let wrap = seal::wrap(&mut entropy, &root, &staff.public, &fresh).map_err(fail)?;
    removed_held.wraps.push(KeyringWrap {
        root,
        key: *fresh.id(),
        member: staff_root,
        recipient: staff.public,
        bytes: encoded(&wrap, Wrap::encode),
    });

    let later = Key::fresh(&mut entropy).map_err(fail)?;
    let writer: [u8; 16] = entropy.bytes();
    let record = Sender::signed(
        &kiosk.device,
        &mut entropy,
        &root,
        (fresh.id(), holder.public()),
        &writer,
        &later,
    )
    .map_err(fail)?;
    let bound = Bound::new(&root, FIELD.0, FIELD.1).map_err(fail)?;
    let mut forged = Vec::new();
    bound
        .seal(
            &mut entropy,
            &Place::Value(None),
            1,
            &later,
            &plain,
            &mut forged,
        )
        .map_err(fail)?;
    let mut later_filed = filed;
    let mut row = value::Object::with_capacity(2);
    row.insert("sender", Value::String(Hex::encode(later.id())));
    row.insert("bytes", Value::Bytes(encoded(&record, Sender::encode)));
    later_filed.push(Value::Object(row));
    removed_held.senders.push(KeyringSender {
        root,
        key: *fresh.id(),
        sender: Hex::encode(later.id()),
        bytes: encoded(&record, Sender::encode),
    });
    let mut after = Sealing::load(&staff.seed, "staff", copied(&removed_held))?;
    let refused_after =
        delivered(&mut after, &forged, &later_filed).is_err_and(|error| error != "forged");
    let first = envelopes.first().ok_or("no record sealed")?;
    let kept_before = delivered(&mut after, first, &later_filed).is_ok_and(|value| visitor(&value));

    let mut removed_kiosk = copied(&kiosk_held);
    extended(&mut removed_kiosk, &root, &[remove, rekey]);
    let resealed = Sealing::load(&kiosk.seed, "kiosk", removed_kiosk)?
        .seal((TABLE, ROW), FIELD, &plain)
        .is_ok();

    Ok(Sealed {
        opened: u64::try_from(opened).map_err(|_| "a count")?,
        unopened: u64::try_from(unopened).map_err(|_| "a count")?,
        enrolled,
        unpinned,
        unenrolled,
        refused_after,
        kept_before,
        resealed,
        bytes,
        signs,
    })
}

/// The sealers' gate and counted lines, and whether it holds.
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let sealed = sealed()?;
    let records = RECORDS;
    let held = sealed.opened == records
        && sealed.unopened == records + 1
        && sealed.enrolled
        && sealed.unpinned
        && sealed.unenrolled
        && sealed.refused_after
        && sealed.kept_before
        && !sealed.resealed
        && sealed.signs == records;
    lines.push(super::super::gate(
        "sealer: a kiosk's records opened by members, never by the kiosk",
        "opened",
        "values",
        (records, records + 1),
        (sealed.opened, sealed.unopened),
        "= records opened; records + 1 unopened by the kiosk",
        held,
    ));
    lines.push(format!(
        "sealer: kiosk: {records} records, {} sender records, {} B ({} B a record; floor 176 B and 1 sign); members opened {}; kiosk opened none of {}; enrolled when pinned {}; unpinned staff refused {}; unpinned kiosk refused {}; removed kiosk's later record waited on, never forged while staff's log could still admit its device {}, earlier kept {}; removed kiosk sealed {}",
        sealed.signs,
        sealed.bytes,
        sealed.bytes / sealed.signs.max(1),
        sealed.opened,
        sealed.unopened,
        sealed.enrolled,
        sealed.unenrolled,
        sealed.unpinned,
        sealed.refused_after,
        sealed.kept_before,
        sealed.resealed,
    ));
    Ok(held)
}
