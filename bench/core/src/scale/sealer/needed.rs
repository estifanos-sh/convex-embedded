//! The `sealer` row's needed audiences: an online seal, or a keyless write, to an audience the
//! session needs waits until that audience's log is read whole in the session at hand
//! (docs/spec/sync/sealer.yaml, Needed; docs/spec/fields/sealed.yaml, Unkeyed).

use seal::layout::{Entry, Kind, Member, Name, Op};
use seal::{Entropy, SealError};
use storage::{KeyringEntry, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::attacks::{vault, waits};
use super::{Account, Deployment, TABLE, copied, encoded, fail, number};
use kernel::Sealing;

/// What the cases counted, each 0 or 1. The faults: an online seal made while the answer of its
/// audience's log stopped short of the length it named; one made after the session's socket or
/// identity ended and before the next one's answer; one left waiting on an answer taken after that
/// end; a keyless write let through online before its audience's answer. The controls: each waited first, and went once the whole answer came.
struct Needed {
    gapped: u64,
    stale: u64,
    joined: u64,
    unkeyed: u64,
    controls: [bool; 5],
}

/// An entries answer of the log `root` that carries no entry and names `length`, as a first page
/// would whose next held the rest.
fn short(root: &Digest, length: usize) -> remote::KeyringAnswer {
    let mut answer = value::Object::with_capacity(2);
    answer.insert("length", number(length));
    answer.insert("entries", Value::Array(Vec::new()));
    remote::KeyringAnswer::Read {
        key: format!("entries:{}", Hex::encode(root)),
        result: Ok(Value::Object(answer)),
    }
}

/// A keyless audience `row` the owner rooted alone: its root and nothing after it, no `Key`
/// (docs/spec/sync/keys.yaml, Generation).
pub(super) fn keyless(
    owner: &Account,
    row: &str,
    held: &mut KeyringsHeld,
) -> Result<Deployment, SealError> {
    let root = Entry::signed(
        &owner.device,
        [0; 32],
        Some(owner.anchor()?),
        Op::Root {
            name: Name::Row {
                table: TABLE.to_owned(),
                row: row.to_owned(),
                keyed: false,
            },
            member: Member {
                kind: Kind::Account,
                key: owner.root()?,
            },
            public: None,
        },
    )?;
    let digest = root.digest()?;
    let entries = vec![KeyringEntry {
        bytes: encoded(&root, Entry::encode),
        recipients: Vec::new(),
    }];
    held.logs.push((digest, entries.clone()));
    Ok(Deployment::new(digest, entries))
}

fn needed(seed: Digest) -> Result<Needed, String> {
    let vaulted = vault(seed, "paged", 3)?;
    let mut device = Sealing::load(&vaulted.owner.seed, "owner", copied(&vaulted.held))?;
    let asked = waits(&mut device, "paged");
    let length = vaulted.deployment.entries.len();
    device.answer(vec![short(&vaulted.deployment.root, length + 1)]);
    let gapped = !waits(&mut device, "paged");
    vaulted.deployment.served(&mut device);
    let whole = !waits(&mut device, "paged");

    let mut seeded = seed;
    seeded[0] ^= 1;
    let vaulted = vault(seeded, "attached", 3)?;
    let mut twin = Sealing::load(&vaulted.owner.seed, "owner", copied(&vaulted.held))?;
    waits(&mut twin, "attached");
    vaulted.deployment.served(&mut twin);
    let read = !waits(&mut twin, "attached");
    let mut device = Sealing::load(&vaulted.owner.seed, "owner", copied(&vaulted.held))?;
    waits(&mut device, "attached");
    vaulted.deployment.served(&mut device);
    device.restarted();
    let stale = !waits(&mut device, "attached");
    vaulted.deployment.served(&mut device);
    let again = !waits(&mut device, "attached");
    let mut device = Sealing::load(&vaulted.owner.seed, "owner", copied(&vaulted.held))?;
    waits(&mut device, "attached");
    device.restarted();
    vaulted.deployment.served(&mut device);
    let joined = waits(&mut device, "attached");

    let mut entropy = Entropy::new([seed[0] ^ 2; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let deployment = keyless(&owner, "plain", &mut held).map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    let unkeyed = device.keyless_online((TABLE, "plain")) != Err("loading".to_owned());
    deployment.served(&mut device);
    let plain = device.keyless_online((TABLE, "plain")) == Ok(true);
    Ok(Needed {
        gapped: u64::from(gapped),
        stale: u64::from(stale),
        joined: u64::from(joined),
        unkeyed: u64::from(unkeyed),
        controls: [asked, whole, read, again, plain],
    })
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let at = needed([90; 32])?;
    let faults = at.gapped + at.stale + at.joined + at.unkeyed;
    let held = faults == 0 && at.controls.iter().all(|control| *control);
    lines.push(super::super::gate(
        "sealer: an online sealed call before its audience is read whole in the session",
        "refused",
        "calls",
        (1, 1),
        (faults, faults),
        "= 0, every control 1",
        held,
    ));
    let [asked, whole, read, again, plain] = at.controls.map(u64::from);
    lines.push(format!(
        "sealer: needed audiences: sealed though its log's answer stopped short {}, after its socket or identity ended before the next answer {}, waiting on an answer taken after that end {}, a keyless write let through before its answer {}; waited first {asked}, sealed once read whole {whole}, sealed once read {read}, sealed once read again {again}, keyless once read {plain}",
        at.gapped, at.stale, at.joined, at.unkeyed,
    ));
    Ok(held)
}
