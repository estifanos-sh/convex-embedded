//! The `sealer` row's woken debts: a keys turn visits only the owed memberships an event woke, so
//! each event an owed add waits on must wake it. Each case leaves one add pending across turns
//! nothing woke, then fires exactly the event it waits on and checks the add is paid: its lodging,
//! its member's account read, its audience's log answered, and a delivery deleting its membership
//! (docs/spec/sync/keys.yaml, Added; docs/spec/sync/sealer.yaml, Owes; Principle 7).

use std::path::Path;

use storage::{EmbeddedStore, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::attacks::{Vault, adds, vault};
use super::{
    Deployment, MEMBERS, TABLE, audience, copied, entry_answer, fail, members_store, number,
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
    fn new(dir: &Path, seed: Digest, at: u16) -> Result<Self, String> {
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
        let store = members_store(dir, &row, &[(member.as_str(), "member0")])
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
    let owner = Owner::new(dir, [97; 32], 211)?;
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
    let owner = Owner::new(dir, [98; 32], 212)?;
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
    let mut owner = Owner::new(dir, [99; 32], 213)?;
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
    let owner = Owner::new(dir, [100; 32], 214)?;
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
