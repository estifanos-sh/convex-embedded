//! The `sealer` row's woken debts: a keys turn visits only the owed memberships an event woke, so
//! each event an owed add waits on must wake it. Each case leaves one add pending across turns
//! nothing woke, then fires exactly the event it waits on and checks the add is paid: its lodging,
//! its member's account read, its audience's log answered, and a delivery deleting its membership.
//! Two removals wait the same way: one on its membership's delete push settling, one on another
//! audience's log vouching for the account that admitted the device (docs/spec/sync/keys.yaml,
//! Added, Trusted; docs/spec/sync/push.yaml, Settles; docs/spec/sync/sealer.yaml, Owes;
//! Principle 7).

use std::path::Path;

use seal::Entropy;
use seal::layout::Wrap;
use storage::{
    AuthoritativeRow, EmbeddedStore, KeyringWrap, KeyringsHeld, RemoteSettlementOutcome,
    RemoteSettlementWrite,
};
use value::{Digest, Hex, Value};

use super::attacks::{Vault, adds, vault};
use super::{
    Account, Deployment, MEMBERS, TABLE, audience, copied, delivered, encoded, entry_answer, fail,
    members_store, number, rekeys,
};
use kernel::Sealing;

/// What one case counted before its event and after it.
struct Woke {
    before: u64,
    after: u64,
}

impl Woke {
    const fn held(&self) -> bool {
        self.before == 0 && self.after == 1
    }
}

/// One case's world: the owner admitted `member0` to one vault, which vouches for it
/// (docs/spec/sync/keys.yaml, Trusted), and owes its add to a second vault `row` it rooted alone,
/// by the membership row `member` its store holds.
struct Owner {
    vault: Vault,
    second: Deployment,
    store: EmbeddedStore,
    row: String,
    member: String,
}

impl Owner {
    /// `deleting` queues a push of the device deleting the membership, which the deployment has not
    /// settled.
    fn new(dir: &Path, seed: Digest, at: u16, deleting: bool) -> Result<Self, String> {
        let first = super::super::store::numbered_id(at, 0);
        let row = super::super::store::numbered_id(at, 1);
        let member = super::super::store::numbered_id(at, 2);
        let mut vault = vault(seed, &first, 1)?;
        let (log, _) =
            audience(&mut vault.entropy, &row, &vault.owner, &[], &mut vault.held).map_err(fail)?;
        let root = log
            .first()
            .ok_or("an audience with no root")?
            .digest()
            .map_err(fail)?;
        let entries = vault
            .held
            .logs
            .iter()
            .find(|(held, _)| *held == root)
            .map(|(_, entries)| entries.clone())
            .ok_or("the second vault's log")?;
        let store = if deleting {
            super::deleted(dir, &row, &member, "member0")
        } else {
            members_store(dir, &row, &[(member.as_str(), "member0")])
        }
        .map_err(|error| error.to_string())?;
        Ok(Self {
            vault,
            second: Deployment::new(root, entries),
            store,
            row,
            member,
        })
    }

    /// The owner's device loading `held`.
    fn device(&self, held: KeyringsHeld) -> Result<Sealing, String> {
        Sealing::load(&self.vault.owner.seed, "owner", held)
    }

    fn owe(&self, device: &mut Sealing) {
        device.owe(
            (TABLE, &self.row),
            "member0",
            (MEMBERS, &self.member),
            false,
        );
    }

    /// Two turns nothing woke, and the adds they signed.
    fn idle(&self, device: &mut Sealing) -> Result<u64, String> {
        device.turn(&self.store)?;
        device.turn(&self.store)?;
        adds(&device.appends())
    }

    /// One turn, and the adds it signed.
    fn turned(&self, device: &mut Sealing) -> Result<u64, String> {
        device.turn(&self.store)?;
        adds(&device.appends())
    }

    /// `member0`'s account log as the deployment answers its entries read.
    fn entries(&self) -> Result<remote::KeyringAnswer, String> {
        let root = self.vault.others[0].root().map_err(fail)?;
        let logged = self
            .vault
            .held
            .logs
            .iter()
            .find(|(held, _)| *held == root)
            .map(|(_, entries)| entries)
            .ok_or("member0's log")?;
        let mut answer = value::Object::with_capacity(2);
        answer.insert("length", number(logged.len()));
        answer.insert(
            "entries",
            Value::Array(
                logged
                    .iter()
                    .enumerate()
                    .map(|(at, entry)| entry_answer(at, entry))
                    .collect(),
            ),
        );
        Ok(remote::KeyringAnswer::Read {
            key: format!("entries:{}", Hex::encode(&root)),
            result: Ok(Value::Object(answer)),
        })
    }
}

/// The add waits on nothing but its own lodging.
fn lodged(dir: &Path) -> Result<Woke, String> {
    let owner = Owner::new(dir, [97; 32], 211, false)?;
    let mut device = owner.device(copied(&owner.vault.held))?;
    let before = owner.idle(&mut device)?;
    owner.owe(&mut device);
    Ok(Woke {
        before,
        after: owner.turned(&mut device)?,
    })
}

/// The add waits on its member's account, which the device does not hold until the deployment
/// answers it.
fn read(dir: &Path) -> Result<Woke, String> {
    let owner = Owner::new(dir, [98; 32], 212, false)?;
    let theirs = owner.vault.others[0].root().map_err(fail)?;
    let mut held = copied(&owner.vault.held);
    held.logs.retain(|(root, _)| *root != theirs);
    let mut device = owner.device(held)?;
    owner.owe(&mut device);
    let before = owner.idle(&mut device)?;
    device.answer(vec![remote::KeyringAnswer::Read {
        key: "user:member0".to_owned(),
        result: Ok(Value::Array(vec![Value::String(Hex::encode(&theirs))])),
    }]);
    device.answer(vec![owner.entries()?]);
    Ok(Woke {
        before,
        after: owner.turned(&mut device)?,
    })
}

/// The add waits on its audience's log, which a re-key the deployment has not answered leaves
/// unsettled.
fn ringed(dir: &Path) -> Result<Woke, String> {
    let mut owner = Owner::new(dir, [99; 32], 213, false)?;
    let mut device = owner.device(copied(&owner.vault.held))?;
    device.rekey_rows(TABLE, std::slice::from_ref(&owner.row))?;
    let rekey = device.appends();
    owner.owe(&mut device);
    let before = owner.idle(&mut device)?;
    let answers = rekey
        .iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: owner
                .second
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
        })
        .collect();
    device.answer(answers);
    Ok(Woke {
        before,
        after: owner.turned(&mut device)?,
    })
}

/// The add waits on its member's account, and a delivery deletes its membership first: the debt
/// is paid, never added.
fn deleted(dir: &Path) -> Result<Woke, String> {
    let owner = Owner::new(dir, [100; 32], 214, false)?;
    let theirs = owner.vault.others[0].root().map_err(fail)?;
    let mut held = copied(&owner.vault.held);
    held.logs.retain(|(root, _)| *root != theirs);
    let mut device = owner.device(held)?;
    owner.owe(&mut device);
    owner.idle(&mut device)?;
    let before = u64::from(device.owed() == 0);
    device.deleted_at((TABLE, &owner.row), "member0", &owner.member, 0);
    let signed = owner.turned(&mut device)?;
    Ok(Woke {
        before,
        after: u64::from(device.owed() == 0 && signed == 0),
    })
}

/// Settles the last push `store` queued as the deployment applying it, its delete of `member`'s
/// membership row with it, and gives its sequence.
fn settle(store: &EmbeddedStore, member: &str) -> Result<i64, String> {
    let (seq, mutation) = store
        .remote()
        .envelope()
        .last()
        .map_err(|error| error.to_string())?
        .ok_or("no queued push")?;
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: &mutation,
            expected_commit_seq: seq,
            now_ms: 1,
            outcome: RemoteSettlementOutcome::Applied {
                ids: Vec::new(),
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: vec![AuthoritativeRow {
                    pairs: storage::Packed::default(),
                    row: None,
                    logical_clock: Some(2),
                    received_time: 2,
                    ..delivered(MEMBERS, member, &[])
                }],
                revisions: std::sync::Arc::from(Vec::new()),
                committed_at: None,
            },
            rows: None,
            observed: None,
        })
        .map_err(|error| error.to_string())?;
    Ok(seq)
}

/// A removal of a user its audience's log never named waits on its membership's delete, which a
/// push of the device queued: the deployment's row stands until the push settles, and once it
/// has, the debt waits on the settlement's wake alone.
fn settled(dir: &Path) -> Result<Woke, String> {
    let owner = Owner::new(dir, [101; 32], 215, true)?;
    let mut device = owner.device(copied(&owner.vault.held))?;
    device.owe(
        (TABLE, &owner.row),
        "member0",
        (MEMBERS, &owner.member),
        true,
    );
    device.caught(&owner.store, &[MEMBERS])?;
    owner.idle(&mut device)?;
    let seq = settle(&owner.store, &owner.member)?;
    owner.idle(&mut device)?;
    let before = u64::from(device.owed() == 0);
    device.settled(seq);
    owner.turned(&mut device)?;
    Ok(Woke {
        before,
        after: u64::from(device.owed() == 0),
    })
}

/// A removal from a vault `member0` rooted, admitting the device, waits on a vouch for
/// `member0`: the device vouches for `member1` in a vault it rooted, and `member1`'s vault admits
/// `member0` only in entries the device has not yet held.
fn vouched(dir: &Path) -> Result<Woke, String> {
    let mut entropy = Entropy::new([102; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let rooter = Account::new(&mut entropy, "member0").map_err(fail)?;
    let voucher = Account::new(&mut entropy, "member1").map_err(fail)?;
    let removed = Account::new(&mut entropy, "member2").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    for other in [&rooter, &voucher, &removed] {
        other.held(&mut entropy, false, &mut held).map_err(fail)?;
    }
    let row = |at| super::super::store::numbered_id(216, at);
    let (vouching, linked, vault, member) = (row(0), row(1), row(2), row(3));
    audience(&mut entropy, &vouching, &owner, &[&voucher], &mut held).map_err(fail)?;
    let (log, _) = audience(
        &mut entropy,
        &linked,
        &voucher,
        &[&owner, &rooter],
        &mut held,
    )
    .map_err(fail)?;
    let root = log
        .first()
        .ok_or("a vault with no root")?
        .digest()
        .map_err(fail)?;
    let rest = held
        .logs
        .iter_mut()
        .find(|(held, _)| *held == root)
        .map(|(_, entries)| entries.split_off(2))
        .ok_or("the linked vault's log")?;
    let members = [&owner, &removed, &voucher];
    let (log, key) = audience(&mut entropy, &vault, &rooter, &members, &mut held).map_err(fail)?;
    let root = log
        .first()
        .ok_or("a vault with no root")?
        .digest()
        .map_err(fail)?;
    let wrap = seal::wrap(&mut entropy, &root, &owner.published, &key).map_err(fail)?;
    let own = owner.root().map_err(fail)?;
    held.wraps.retain(|held| held.root != root);
    held.wraps.push(KeyringWrap {
        root,
        key: *key.id(),
        member: own,
        recipient: owner.public,
        bytes: encoded(&wrap, Wrap::encode),
    });
    let store = members_store(dir, &vault, &[(member.as_str(), "member2")])
        .map_err(|error| error.to_string())?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    device.owe((TABLE, &vault), "member2", (MEMBERS, &member), true);
    device.turn(&store)?;
    device.turn(&store)?;
    let before = rekeys(&device.appends())?.0;
    device.extend((TABLE, &linked), rest);
    device.turn(&store)?;
    Ok(Woke {
        before,
        after: u64::from(rekeys(&device.appends())?.0 > 0),
    })
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("device-harness");
    let mut held = true;
    for (item, woke) in [
        ("sealer: an owed add paid once lodged", lodged(&dir)?),
        (
            "sealer: an owed add paid once its member's account is read",
            read(&dir)?,
        ),
        (
            "sealer: an owed add paid once its audience's log is answered",
            ringed(&dir)?,
        ),
        (
            "sealer: an owed add paid once a delivery deletes its membership",
            deleted(&dir)?,
        ),
        (
            "sealer: an owed removal paid once its membership's delete push settles",
            settled(&dir)?,
        ),
        (
            "sealer: an owed removal re-keyed once another audience's log vouches for its admitter",
            vouched(&dir)?,
        ),
    ] {
        let holds = woke.held();
        lines.push(super::super::gate(
            item,
            "paid",
            "before its event, then after",
            (1, 1),
            (woke.before, woke.after),
            "0 then 1",
            holds,
        ));
        held &= holds;
    }
    Ok(held)
}
