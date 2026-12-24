//! The `sealer` row's draw past a queued push: two devices of one seed, neither holding a sender
//! record of the audience, draw the same key, so a handle one's queued push names is the one the
//! next draw would take, and passes over (docs/spec/sync/keys.yaml, Ordered). Beside it, a store
//! that names a sender record unanswered and holds none of it is refused as one it cannot read, so
//! no write under that key is refused for the store's own damage (docs/spec/storage/end.md, Corrupt).

use kernel::Sealing;
use seal::Entropy;
use storage::{KeyringUnsent, KeyringsHeld};
use value::Value;

use super::{Account, FIELD, TABLE, audience, copied, fail, keyed};
use crate::scale::scratch;

const ROW: &str = "drawn";

/// The handle of the key a device of `owner` draws, its queued push naming `named`'s.
fn drawn(owner: &Account, held: &KeyringsHeld, named: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut device = Sealing::load(&owner.seed, "owner", copied(held))?;
    if let Some(envelope) = named {
        device.queue_under(envelope)?;
    }
    device.seal((TABLE, ROW), FIELD, &Value::Null.encode())
}

/// Whether a store naming `held`'s sender records unanswered, and holding them where `whole`, reads.
fn reads(held: &KeyringsHeld, whole: bool) -> Result<bool, String> {
    let mut kept = copied(held);
    kept.unsent = held
        .senders
        .iter()
        .map(|sender| KeyringUnsent {
            root: sender.root,
            key: sender.key,
            sender: sender.sender.clone(),
        })
        .collect();
    if !whole {
        kept.senders.clear();
    }
    let dir = scratch(None, "drawn");
    let store = keyed(&dir, &format!("unanswered-{whole}"), &kept)?;
    match store.keyrings().held("bench") {
        Ok(_) => Ok(true),
        Err(error) if error.code() == "EMBEDDED_STORE_ENDED" => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut entropy = Entropy::new([103; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    audience(&mut entropy, ROW, &owner, &[], &mut held).map_err(fail)?;
    if held.senders.is_empty() || !reads(&held, true)? {
        return Err("a store holding its unanswered sender record did not read".to_owned());
    }
    let read = u64::from(reads(&held, false)?);
    held.senders.clear();
    let handle = |envelope: &[u8]| seal::sealed_under(envelope).map(|under| under.handle);
    let first = drawn(&owner, &held, None)?;
    let again = handle(&drawn(&owner, &held, None)?).map_err(fail)?;
    let past = handle(&drawn(&owner, &held, Some(&first))?).map_err(fail)?;
    let first = handle(&first).map_err(fail)?;
    if again != first {
        return Err("two devices of one seed drew two keys".to_owned());
    }
    let taken = u64::from(past == first);
    lines.push(super::super::gate(
        "sealer: a key drawn while a queued push names the handle it would take",
        "handles shared",
        "handles",
        (1, 1),
        (taken, taken),
        "= 0",
        taken == 0,
    ));
    lines.push(super::super::gate(
        "sealer: a store naming a sender record unanswered that it holds none of",
        "stores read",
        "stores",
        (1, 1),
        (read, read),
        "= 0",
        read == 0,
    ));
    Ok(taken == 0 && read == 0)
}
