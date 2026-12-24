//! The `sealer` row's brought wraps: a wrap a link to a device of this account brings opens the
//! newest generation only under the recipient the device's own verified logs give it, once its
//! `Key` is verified; a forged one opens nothing and keeps no answer from opening it, one to
//! another account is never kept, and none replaces a wrap the device holds
//! (docs/spec/sync/peers.yaml, Room, Keyrings; docs/spec/sync/keys.yaml, Held).

use std::path::Path;

use kernel::Sealing;
use storage::KeyringWrap;
use value::{Hex, Value};

use super::attacks::{Vault, sealed, vault};
use super::{TABLE, copied, fail};
use crate::scale::scratch;

const ROW: &str = "brought";
/// How often one forged wrap is brought again.
const ARRIVALS: usize = 4;

/// An owner's device that read the re-key after its owner's other device removed `member0`, and
/// holds no wrap of it.
fn fresh(vault: &Vault) -> Result<Sealing, String> {
    let mut device = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    let length = vault.deployment.entries.len() as u64;
    sealed(&mut device, ROW);
    for _ in 0..4 {
        if device.held_length((TABLE, ROW)).1 >= length {
            return Ok(device);
        }
        vault.deployment.served(&mut device);
    }
    Err(format!(
        "a device read {:?} of the deployment's {length} entries",
        device.held_length((TABLE, ROW))
    ))
}

/// A deployment's answer of `wrap`, as the wrap read answers it.
fn answer(wrap: &KeyringWrap) -> remote::KeyringAnswer {
    let mut value = value::Object::with_capacity(3);
    value.insert("key", Value::String(Hex::encode(&wrap.key)));
    value.insert("recipient", Value::Bytes(wrap.recipient.to_vec()));
    value.insert("bytes", Value::Bytes(wrap.bytes.clone()));
    remote::KeyringAnswer::Read {
        key: format!("wrap:{}", Hex::encode(&wrap.root)),
        result: Ok(Value::Object(value)),
    }
}

/// What each brought wrap did: whether a forged wrap opened the re-key, ended the device's read
/// of its wrap, kept the deployment's wrap from opening it, moved its reads when brought again, or
/// kept a genuine brought one from
/// opening it; whether a wrap to another account was kept; whether the account's own wrap left
/// it unopened; whether a forged wrap after it moved what it seals under.
fn brought() -> Result<[u64; 8], String> {
    let mut vault = vault([77; 32], ROW, 3)?;
    let mut remover = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    remover.remove((TABLE, ROW), "member0")?;
    while vault.deployment.appended(&mut remover) > 0 {}
    let root = vault.deployment.root;
    let first = *vault.key.id();
    let own = remover
        .kept()
        .wraps
        .into_iter()
        .find(|wrap| wrap.root == root && wrap.key != first)
        .ok_or("the remover kept no wrap of its re-key")?;
    let mut forged = own.clone();
    let last = forged.bytes.len() - 1;
    forged.bytes[last] ^= 1;
    let mut theirs = own.clone();
    theirs.member = vault
        .others
        .get(1)
        .ok_or("an audience of one member")?
        .root()
        .map_err(fail)?;

    let mut device = fresh(&vault)?;
    if let Some(at) = sealed(&mut device, ROW) {
        return Err(format!(
            "a device holding no wrap of the re-key sealed under {at}, held {:?}, deployment {}",
            device.held_length((TABLE, ROW)),
            vault.deployment.entries.len()
        ));
    }
    let asked = |device: &mut Sealing| device.reads().keys().any(|key| key.starts_with("wrap:"));
    if !asked(&mut device) {
        return Err("a device holding no wrap of the re-key asks the deployment none".to_owned());
    }
    device.bring(forged.clone());
    let opened = u64::from(sealed(&mut device, ROW).is_some());
    let unasked = u64::from(!asked(&mut device));
    device.answer(vec![answer(&own)]);
    let kept = u64::from(sealed(&mut device, ROW) != Some(1));

    let mut device = fresh(&vault)?;
    let before = device.reads();
    for _ in 0..ARRIVALS {
        device.bring(forged.clone());
    }
    let looped = u64::from(device.reads() != before || !asked(&mut device));
    device.bring(own.clone());
    let blocked = u64::from(sealed(&mut device, ROW) != Some(1));

    let mut device = fresh(&vault)?;
    let foreign = u64::from(device.bring(theirs));

    let mut device = fresh(&vault)?;
    device.bring(own);
    let unopened = u64::from(sealed(&mut device, ROW) != Some(1));
    let replaced = u64::from(device.bring(forged)) + u64::from(sealed(&mut device, ROW) != Some(1));
    Ok([
        opened, unasked, kept, looped, blocked, foreign, unopened, replaced,
    ])
}

/// docs/spec/sync/peers.yaml, Room: what a device holding its account's wrap of the newest
/// generation offers a device of its account whose log stands at that `Key`, its entries brought
/// by another member and no wrap of it held (1 where it offers it), and its own tips (0); whether
/// either device's tips are marked wrapless, the one holding the wrap and the other; and whether a
/// device of the member the re-key removed marks its tip (0).
fn standing(dir: &Path) -> Result<[u64; 5], String> {
    let mut vault = vault([78; 32], ROW, 3)?;
    let mut remover = Sealing::load(&vault.owner.seed, "owner", copied(&vault.held))?;
    remover.remove((TABLE, ROW), "member0")?;
    while vault.deployment.appended(&mut remover) > 0 {}
    let root = vault.deployment.root;
    let first = *vault.key.id();
    let own = remover
        .kept()
        .wraps
        .into_iter()
        .find(|wrap| wrap.root == root && wrap.key != first)
        .ok_or("the remover kept no wrap of its re-key")?;
    let store = |name: &str| super::blank(dir, name).map_err(|error| error.to_string());
    let mut phone = fresh(&vault)?;
    phone.bring(own);
    let phone_store = store("scale-sealer-standing-phone")?;
    phone.seed(&phone_store, &vault.held)?;
    phone.keep(&phone_store)?;
    let mut laptop = fresh(&vault)?;
    let laptop_store = store("scale-sealer-standing-laptop")?;
    laptop.seed(&laptop_store, &vault.held)?;
    laptop.keep(&laptop_store)?;
    let member0 = vault.others.first().ok_or("an audience of no members")?;
    let accounts: Vec<&super::Account> = std::iter::once(&vault.owner)
        .chain(vault.others.iter())
        .collect();
    let gone_held = super::member(
        &mut vault.entropy,
        member0,
        Some(&vault.owner),
        &accounts,
        &vault.held,
        (root, &vault.key),
    )?;
    let mut gone = Sealing::load(&member0.seed, "member0", copied(&gone_held))?;
    let length = vault.deployment.entries.len() as u64;
    sealed(&mut gone, ROW);
    for _ in 0..4 {
        if gone.held_length((TABLE, ROW)).1 >= length {
            break;
        }
        vault.deployment.served(&mut gone);
    }
    let gone_store = store("scale-sealer-standing-gone")?;
    gone.seed(&gone_store, &gone_held)?;
    gone.keep(&gone_store)?;
    let marked = |tips: &[remote::link::wire::Tip]| {
        tips.iter()
            .filter(|tip| tip.root == root && tip.wrapless)
            .count() as u64
    };
    let (mine, theirs) = (phone.tips(&phone_store)?, laptop.tips(&laptop_store)?);
    Ok([
        phone.offered(&phone_store, &theirs)?,
        phone.offered(&phone_store, &mine)?,
        marked(&mine),
        marked(&theirs),
        marked(&gone.tips(&gone_store)?),
    ])
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let [
        opened,
        unasked,
        kept,
        looped,
        blocked,
        foreign,
        unopened,
        replaced,
    ] = brought()?;
    let mut held = true;
    for (case, at) in [
        ("a forged wrap opened the re-key", opened),
        ("a forged wrap ended the read of the deployment's", unasked),
        ("a forged wrap kept the deployment's from opening it", kept),
        ("the same forged wrap brought again moved the reads", looped),
        (
            "a forged wrap kept a genuine one brought after from opening it",
            blocked,
        ),
        ("a wrap to another account kept", foreign),
        ("the account's own wrap left the re-key unopened", unopened),
        (
            "a forged wrap after it moved what the device seals under",
            replaced,
        ),
    ] {
        held &= at == 0;
        lines.push(super::super::gate(
            format!("sealer: a wrap a link brought, {case}"),
            "opened",
            "wraps",
            (1, 1),
            (at, at),
            "= 0",
            at == 0,
        ));
    }
    let dir = scratch(None, "brought");
    let [offered, own, holding, standing_marked, gone] = standing(&dir)?;
    for (case, unit, at, bound) in [
        (
            "a wrap a link offers a device of its account whose log stands at its Key",
            "offered",
            offered,
            1,
        ),
        (
            "a wrap a link offers tips at its own place with no mark",
            "offered",
            own,
            0,
        ),
        (
            "tips of a device holding the newest wrap marked wrapless",
            "marked",
            holding,
            0,
        ),
        (
            "tips of a device at the newest Key holding no wrap of it marked wrapless",
            "marked",
            standing_marked,
            1,
        ),
        (
            "tips of a device of the member the re-key removed marked wrapless",
            "marked",
            gone,
            0,
        ),
    ] {
        held &= at == bound;
        lines.push(super::super::gate(
            format!("sealer: {case}"),
            unit,
            "wraps",
            (1, 1),
            (at, at),
            &format!("= {bound}"),
            at == bound,
        ));
    }
    Ok(held)
}
