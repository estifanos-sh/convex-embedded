//! The `sealer` row's `_embedded/keys` acts, driven through the keys as the module's mutations
//! drive them: a locked device joining by its account's link code, the shown recovery code
//! confirmed, and the current device removing itself, each at an account of `n` and `10n` devices,
//! counted by what the device appended and asked of its slots; and that no append carries the
//! code it was typed; and a fresh device approved by the request its screen shows, a request of
//! another account refused and an `Approved` whose proof the fresh device's secret did not make
//! left untaken (docs/spec/sync/keys.yaml, Unlock, Approved, Leave).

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
    /// What `_embedded/keys` reads moved over the act, and how often a call that waited on moved
    /// it with nothing new to wait on.
    restated: u64,
    idle: u64,
    /// The generations the device took as its account's newest, and the wraps it kept in its
    /// store for them.
    adopted: u64,
    kept: u64,
    /// The payload the appends carry as the entries and wraps encode, apart from the call's
    /// own fields, and what else the call encodes: ids as hex text, recipients, kinds, and the
    /// framing (field names, tags and lengths).
    payload: u64,
    hexed: u64,
    recipients: u64,
    kinds: u64,
    /// The appends the device of the account a reset dropped signs to join it again.
    rejoined: u64,
}

impl Acted {
    /// What the call's bytes hold beyond the payload, the hex ids, the recipients and the kinds:
    /// its field names, tags and lengths.
    fn framing(&self) -> u64 {
        self.bytes
            .saturating_sub(self.payload + self.hexed + self.recipients + self.kinds)
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text,
        _ => "",
    }
}

/// The length of the byte or text field `name` of `row`.
fn wrapped(row: &value::Object, name: &str) -> usize {
    match row.get(name) {
        Some(Value::Bytes(bytes)) => bytes.len(),
        Some(Value::String(text)) => text.len(),
        _ => 0,
    }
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
        acted.hexed += u64::try_from(wrapped(&append.args, "root")).unwrap_or(u64::MAX);
        for field in ["entries", "wraps"] {
            if let Some(Value::Array(items)) = append.args.get(field) {
                for item in items {
                    let (bytes, hexed, recipient, kind) = match item {
                        Value::Bytes(bytes) => (bytes.len(), 0, 0, 0),
                        Value::Object(row) => (
                            wrapped(row, "bytes"),
                            wrapped(row, "key") + wrapped(row, "member"),
                            wrapped(row, "recipient"),
                            row.get("kind").map_or_default(|kind| text(kind).len()),
                        ),
                        _ => (0, 0, 0, 0),
                    };
                    acted.payload += u64::try_from(bytes).unwrap_or(u64::MAX);
                    acted.hexed += u64::try_from(hexed).unwrap_or(u64::MAX);
                    acted.recipients += u64::try_from(recipient).unwrap_or(u64::MAX);
                    acted.kinds += u64::try_from(kind).unwrap_or(u64::MAX);
                }
            }
        }
    }
}

/// Reruns of the waiting call `again` that move nothing the device reads.
fn idle(
    keys: &mut Sealing,
    again: &mut dyn FnMut(&mut Sealing) -> Result<bool, String>,
) -> Result<u64, String> {
    let before = keys.restatements();
    for _ in 0..3 {
        again(keys)?;
    }
    Ok(keys.restatements() - before)
}

/// The public the deployment answers `keys`' read of a request's published key with, the read
/// named by `name` (docs/spec/sync/seal.yaml, Requested): whether `keys` asked it.
fn published(keys: &mut Sealing, name: &[u8; 32], public: &seal::layout::Public) -> bool {
    let key = format!("published:{}", Hex::encode(name));
    if !keys.reads().contains_key(&key) {
        return false;
    }
    let mut answer = value::Object::with_capacity(1);
    answer.insert(
        "public",
        Value::Bytes(encoded(public, seal::layout::Public::encode)),
    );
    keys.answer(vec![remote::KeyringAnswer::Read {
        key,
        result: Ok(Value::Object(answer)),
    }]);
    true
}

/// The deployment's log of `account` as a store holds it.
fn deployed(entropy: &mut Entropy, account: &Account) -> Result<Deployment, String> {
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let (root, entries) = held.logs.pop().ok_or("an account not held")?;
    Ok(Deployment::new(root, entries))
}

/// Each append `keys` signed, ordered by `deployment`, and the log read back.
fn ordered(deployment: &mut Deployment, keys: &mut Sealing, appends: Vec<remote::KeyringAppend>) {
    let answers = appends
        .into_iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: deployment
                .append(&append.args)
                .map_err(remote::KeyringRefusal::plain),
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
    let mut deployment = Deployment::new(
        root,
        vec![storage::KeyringEntry {
            bytes: first.clone(),
            recipients: Vec::new(),
        }],
    );
    let mut args = append.args.clone();
    args.insert("entries", Value::Array(rest.to_vec()));
    deployment.append(&args)?;
    Ok(deployment)
}

/// A fresh device of `account`'s user joining by its link code: locked, then unlocked.
fn join(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let root = account.root().map_err(fail)?;
    let Some(Op::Linked {
        key, nonce, sealed, ..
    }) = account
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
    let wrap = seal::wrap(entropy, &root, link.holder().published(), &account.key).map_err(fail)?;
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
    let started = keys.restatements();
    if keys.unlock(&text)? {
        return Err("a join that waited on no wrap".to_owned());
    }
    acted.idle += idle(&mut keys, &mut |keys| keys.unlock(&text))?;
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
    acted.idle += idle(&mut keys, &mut |keys| keys.unlock(&text))?;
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
    acted.restated = keys.restatements() - started;
    acted.adopted = keys.adopted();
    acted.kept = u64::try_from(keys.kept().wraps.len()).unwrap_or(u64::MAX);
    Ok(acted)
}

/// A fresh device of an account of `others + 1` devices, which lost them all, resetting it by
/// the recovery code its first device showed: locked, then unlocked, its log holding one record.
#[expect(
    clippy::too_many_lines,
    reason = "one reset as its caller drives it: the account, the wrap read, the slot, the record, the order"
)]
fn reset(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let seed = entropy.draw();
    let mut first = Sealing::load(&seed, "owner", KeyringsHeld::default())?;
    let code = Code::fresh(entropy);
    first.root_with(*code.bytes())?;
    let appends = first.appends();
    let append = appends.first().ok_or("no account root appended")?;
    let mut deployment = rooted(append)?;
    let root = deployment.root;
    let rescue = code.member(&root, Kind::Recovery).map_err(fail)?;
    let wrap = super::linked::wrap_to(append, &rescue.key())?;
    first.answer(vec![remote::KeyringAnswer::Appended {
        id: append.id,
        result: deployment.answer().map_err(remote::KeyringRefusal::plain),
    }]);
    let device = Device::new(&seed).map_err(fail)?;
    for _ in 0..others {
        let other = Device::new(&entropy.draw()).map_err(fail)?;
        let added = Entry::signed(
            &device,
            deployment.head()?,
            None,
            Op::Approved {
                member: other.key(),
                proof: seal::Request::new(&other, &root)
                    .and_then(|request| request.proof(&root))
                    .map_err(fail)?,
                public: other.holder().published().clone(),
            },
        )
        .map_err(fail)?;
        deployment.entries.push(storage::KeyringEntry {
            bytes: encoded(&added, Entry::encode),
            recipients: Vec::new(),
        });
    }
    let fresh = entropy.draw();
    let mut keys = Sealing::load(&fresh, "owner", KeyringsHeld::default())?;
    keys.found(&[root]);
    deployment.served(&mut keys);
    if keys.state().is_none_or(|(unlocked, ..)| unlocked) {
        return Err("a fresh device not locked".to_owned());
    }
    let text = code.text();
    let mut acted = Acted::default();
    let started = keys.restatements();
    if keys.unlock(&text)? {
        return Err("a reset that waited on no wrap".to_owned());
    }
    acted.idle += idle(&mut keys, &mut |keys| keys.unlock(&text))?;
    let asked = format!("rescue:{}", Hex::encode(&root));
    if !keys.reads().contains_key(&asked) {
        return Err("a reset that read no recovery wrap".to_owned());
    }
    let mut answer = value::Object::with_capacity(3);
    answer.insert("key", Value::String(Hex::encode(&[0; 32])));
    answer.insert("recipient", Value::Bytes(rescue.holder().public().to_vec()));
    answer.insert("bytes", Value::Bytes(encoded(&wrap, Wrap::encode)));
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: asked,
        result: Ok(Value::Object(answer)),
    }]);
    keys.unlock(&text)?;
    if keys.slot() != Some("mint") {
        return Err("a reset that asked no fresh recovery code".to_owned());
    }
    acted.idle += idle(&mut keys, &mut |keys| keys.unlock(&text))?;
    let minted = Code::fresh(entropy);
    keys.slotted(&root, Some(*minted.bytes()));
    keys.unlock(&text)?;
    acted.idle += idle(&mut keys, &mut |keys| keys.unlock(&text))?;
    let appends = keys.appends();
    count(&appends, Some(code.bytes()), &mut acted);
    let reset = appends
        .first()
        .map(|append| remote::KeyringAppend {
            id: append.id,
            path: append.path,
            args: append.args.clone(),
            carried: None,
        })
        .ok_or("a reset that appended nothing")?;
    for append in &appends {
        let args = Value::Object(append.args.clone()).encode();
        acted.quoted += u64::from(
            args.windows(text.len())
                .any(|window| window == text.as_bytes())
                || args
                    .windows(minted.bytes().len())
                    .any(|window| window == minted.bytes()),
        );
    }
    ordered(&mut deployment, &mut keys, appends);
    acted.ended = u64::from(
        keys.unlock(&text)?
            && keys
                .state()
                .is_some_and(|(unlocked, _, recovery, _)| unlocked && recovery.is_some()),
    );
    acted.restated = keys.restatements() - started;
    acted.adopted = keys.adopted();
    acted.kept = u64::try_from(keys.kept().wraps.len()).unwrap_or(u64::MAX);
    let again = rejoin(&mut deployment, &seed, &keys, &reset)?;
    acted.rejoined = again;
    acted.ended &= u64::from(again == 1);
    Ok(acted)
}

/// The first device of the account, which the reset dropped, joining it again by the link the
/// reset's device shows: the one append of its `Add`, admitted again as the component does after
/// a `Reset`.
fn rejoin(
    deployment: &mut Deployment,
    seed: &value::Digest,
    keys: &Sealing,
    reset: &remote::KeyringAppend,
) -> Result<u64, String> {
    let root = deployment.root;
    let text = keys
        .state()
        .and_then(|(_, link, ..)| link)
        .ok_or("no link shown after a reset")?;
    let code = Code::decode(&text).ok_or("a link text")?;
    let link = code.member(&root, Kind::Link).map_err(fail)?;
    let wrap = super::linked::wrap_to(reset, &link.key())?;
    let mut again = Sealing::load(seed, "owner", KeyringsHeld::default())?;
    again.found(&[root]);
    deployment.served(&mut again);
    if again.state().is_none_or(|(unlocked, ..)| unlocked) {
        return Err("a device the reset dropped not locked".to_owned());
    }
    again
        .unlock(&text)
        .map_err(|e| format!("rejoin start: {e}"))?;
    let mut answer = value::Object::with_capacity(3);
    answer.insert("key", Value::String(Hex::encode(&[0; 32])));
    answer.insert("recipient", Value::Bytes(link.holder().public().to_vec()));
    answer.insert("bytes", Value::Bytes(encoded(&wrap, Wrap::encode)));
    again.answer(vec![remote::KeyringAnswer::Read {
        key: format!("link:{}", Hex::encode(&root)),
        result: Ok(Value::Object(answer)),
    }]);
    let mut signed = 0;
    let mut ended = false;
    for _ in 0..4 {
        ended = again.unlock(&text)?;
        if ended {
            break;
        }
        let appends = again.appends();
        signed += u64::try_from(appends.len()).unwrap_or(u64::MAX);
        ordered(deployment, &mut again, appends);
    }
    Ok(if ended { signed } else { 0 })
}

/// A device that holds no keys, its account's log held or not, asked its state with no session:
/// loading while a session may answer, `EMBEDDED_UNHELD` once none can; and the device that holds
/// its keys answering as ever.
fn offline(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let seed = entropy.draw();
    let fresh = Sealing::load(&seed, "owner", copied(&held))?;
    let loading = fresh.state_when(true) == Ok(None);
    let refused = fresh
        .state_when(false)
        .is_err_and(|failure| failure.code.as_deref() == Some("EMBEDDED_UNHELD"));
    let mut own = KeyringsHeld::default();
    account.held(entropy, true, &mut own).map_err(fail)?;
    let device = Sealing::load(&account.seed, "owner", own)?;
    let holding = device
        .state_when(false)
        .is_ok_and(|state| state.is_some_and(|(unlocked, ..)| unlocked));
    Ok(Acted {
        ended: u64::from(loading && refused && holding),
        ..Acted::default()
    })
}

/// A fresh device whose account's `find` the deployment refused: with no code, `keys.state`
/// answers `EMBEDDED_REPLICATION`, the deployment's own failure, as a hosted query's is; with a
/// code and refusal, both whole (docs/spec/sync/keys.yaml, Unlocked).
fn refused(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let mut typed = true;
    for (refusal, code, subtype) in [
        (
            remote::KeyringRefusal::plain("Server Error".to_owned()),
            "EMBEDDED_REPLICATION",
            None,
        ),
        (
            remote::KeyringRefusal {
                code: "EMBEDDED_INADMISSIBLE".to_owned(),
                refusal: Some("limitExceeded".to_owned()),
                message: "past a limit".to_owned(),
                removed: None,
            },
            "EMBEDDED_INADMISSIBLE",
            Some("limitExceeded"),
        ),
    ] {
        let seed = entropy.draw();
        let mut fresh = Sealing::load(&seed, "owner", copied(&held))?;
        fresh.answer(vec![remote::KeyringAnswer::Read {
            key: "find".to_owned(),
            result: Err(refusal),
        }]);
        typed &= fresh.state_when(true).is_err_and(|failure| {
            failure.code.as_deref() == Some(code) && failure.refusal.as_deref() == subtype
        });
    }
    Ok(Acted {
        ended: u64::from(typed),
        ..Acted::default()
    })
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
        result: deployment.answer().map_err(remote::KeyringRefusal::plain),
    }]);
    let device = Device::new(&seed).map_err(fail)?;
    for _ in 0..others {
        let pin = Entry::signed(
            &device,
            deployment.head()?,
            None,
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
    let ended = keys.unlock(&text)?;
    count(&keys.appends(), Some(code.bytes()), &mut acted);
    acted.ended = u64::from(
        ended
            && shown == text
            && keys
                .state()
                .is_some_and(|(_, _, recovery, _)| recovery.is_none()),
    );
    Ok(acted)
}

/// The device-wrap row of `append` to `member`, as the deployment's wrap read answers it.
fn wrap_row(append: &remote::KeyringAppend, member: &[u8; 32]) -> Result<Value, String> {
    let Some(Value::Array(wraps)) = append.args.get("wraps") else {
        return Err("an append with no wraps".to_owned());
    };
    let named = Hex::encode(member);
    wraps
        .iter()
        .find(|wrap| wrap.get("member").and_then(Value::as_str) == Some(named.as_str()))
        .cloned()
        .ok_or_else(|| "no wrap to the member".to_owned())
}

/// The unlocked device of `account` and the deployment's log of it, the device served it.
fn approver(entropy: &mut Entropy, account: &Account) -> Result<(Deployment, Sealing), String> {
    let deployment = deployed(entropy, account)?;
    let mut own = KeyringsHeld::default();
    account.held(entropy, true, &mut own).map_err(fail)?;
    let mut keys = Sealing::load(&account.seed, "owner", own)?;
    deployment.served(&mut keys);
    if !keys.state().is_some_and(|(unlocked, ..)| unlocked) {
        return Err("an account's device not unlocked".to_owned());
    }
    Ok((deployment, keys))
}

/// A fresh device of `account`'s user, signed in and locked, served `deployment`'s log.
fn locked(
    entropy: &mut Entropy,
    account: &Account,
    deployment: &Deployment,
    seed: &value::Digest,
) -> Result<Sealing, String> {
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let mut keys = Sealing::load(seed, "owner", held)?;
    keys.found(&[deployment.root]);
    deployment.served(&mut keys);
    if keys.state().is_none_or(|(unlocked, ..)| unlocked) {
        return Err("a fresh device not locked".to_owned());
    }
    if keys.request().is_some() {
        return Err("an unpublished device showed a request".to_owned());
    }
    let device = Device::new(seed).map_err(fail)?;
    let name = device.holder().public();
    keys.answer(vec![remote::KeyringAnswer::Read {
        key: format!("published:{}", Hex::encode(name)),
        result: Ok(Value::Null),
    }]);
    if keys.request().is_some() {
        return Err("a missing public made a request visible".to_owned());
    }
    if !published(&mut keys, name, device.holder().published()) || keys.request().is_none() {
        return Err("a published device showed no request".to_owned());
    }
    Ok(keys)
}

/// A fresh device of an account of `others + 1` devices approved by the request it shows: the
/// account's device appends its `Approved` and a wrap, and the fresh device, unlocked, its
/// `Labeled`.
fn approve(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let (mut deployment, mut keys) = approver(entropy, &account)?;
    let seed = entropy.draw();
    let mut fresh = locked(entropy, &account, &deployment, &seed)?;
    let device = Device::new(&seed).map_err(fail)?;
    let member = device.key();
    let text = fresh
        .request()
        .ok_or("a locked device that shows no request")?;
    let mut acted = Acted::default();
    let started = keys.restatements();
    let Ok(false) = keys.unlock(&text) else {
        return Ok(acted);
    };
    let name = seal::Request::decode(&text)
        .map(|request| *request.name())
        .ok_or("a request that does not decode")?;
    let asked = keys.appends().is_empty()
        && published(&mut keys, &name, device.holder().published())
        && matches!(keys.unlock(&text), Ok(false));
    acted.idle += idle(&mut keys, &mut |keys| keys.unlock(&text))?;
    let appends = keys.appends();
    count(&appends, Some(text.as_bytes()), &mut acted);
    let row = appends
        .first()
        .map(|append| wrap_row(append, &member))
        .ok_or("an approval that appended nothing")??;
    ordered(&mut deployment, &mut keys, appends);
    let approved = keys.unlock(&text)?;
    acted.restated = keys.restatements() - started;
    deployment.served(&mut fresh);
    fresh.answer(vec![remote::KeyringAnswer::Read {
        key: format!("wrap:{}", Hex::encode(&deployment.root)),
        result: Ok(row),
    }]);
    fresh.relabel()?;
    let labels = fresh.appends();
    count(&labels, None, &mut acted);
    ordered(&mut deployment, &mut fresh, labels);
    acted.ended = u64::from(
        asked
            && approved
            && fresh.state().is_some_and(|(unlocked, ..)| unlocked)
            && fresh.request().is_none()
            && !fresh.relabel()?,
    );
    acted.adopted = fresh.adopted();
    acted.kept = u64::try_from(fresh.kept().wraps.len()).unwrap_or(u64::MAX);
    Ok(acted)
}

/// A request naming another account, read by the device of an account of `others + 1` devices:
/// refused `EMBEDDED_INVALID_ARGUMENT`, appending nothing; a request whose device's published key
/// the deployment answers with another device's, or answers it holds none of, refused alike; and
/// an `Approved` of a fresh device whose
/// proof that device's secret for the account's root did not make, which it does not take.
fn forged(entropy: &mut Entropy, others: usize) -> Result<Acted, String> {
    let account = Account::with(entropy, "owner", others).map_err(fail)?;
    let (mut deployment, mut keys) = approver(entropy, &account)?;
    let root = deployment.root;
    let elsewhere = Account::new(entropy, "other")
        .and_then(|other| other.root())
        .map_err(fail)?;
    let seed = entropy.draw();
    let device = Device::new(&seed).map_err(fail)?;
    let request = seal::Request::new(&device, &elsewhere).map_err(fail)?;
    let mut acted = Acted::default();
    let refused = keys
        .unlock(&request.text())
        .is_err_and(|error| error.starts_with("EMBEDDED_INVALID_ARGUMENT"));
    count(&keys.appends(), None, &mut acted);
    let substituted = {
        let shown = Device::new(&entropy.draw()).map_err(fail)?;
        let other = Device::new(&entropy.draw()).map_err(fail)?;
        let text = seal::Request::new(&shown, &root).map_err(fail)?.text();
        let waited = matches!(keys.unlock(&text), Ok(false));
        let asked = published(
            &mut keys,
            &seal::named(shown.holder().published()),
            other.holder().published(),
        );
        waited
            && asked
            && keys
                .unlock(&text)
                .is_err_and(|error| error.starts_with("EMBEDDED_INVALID_ARGUMENT"))
            && keys.appends().is_empty()
    };
    // docs/spec/sync/seal.yaml, Requested
    let unpublished = {
        let shown = Device::new(&entropy.draw()).map_err(fail)?;
        let text = seal::Request::new(&shown, &root).map_err(fail)?.text();
        let key = format!(
            "published:{}",
            Hex::encode(&seal::named(shown.holder().published()))
        );
        let waited = matches!(keys.unlock(&text), Ok(false)) && keys.reads().contains_key(&key);
        keys.answer(vec![remote::KeyringAnswer::Read {
            key,
            result: Ok(Value::Null),
        }]);
        waited
            && keys
                .unlock(&text)
                .is_err_and(|error| error.starts_with("EMBEDDED_INVALID_ARGUMENT"))
            && keys.appends().is_empty()
    };
    let proof = request.proof(&root).map_err(fail)?;
    let approved = Entry::signed(
        &account.device,
        deployment.head()?,
        None,
        Op::Approved {
            member: device.key(),
            proof,
            public: device.holder().published().clone(),
        },
    )
    .map_err(fail)?;
    deployment.entries.push(storage::KeyringEntry {
        bytes: encoded(&approved, Entry::encode),
        recipients: Vec::new(),
    });
    let recipient = *device.holder().public();
    let wrap =
        seal::wrap(entropy, &root, device.holder().published(), &account.key).map_err(fail)?;
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let mut fresh = Sealing::load(&seed, "owner", held)?;
    fresh.found(&[root]);
    deployment.served(&mut fresh);
    let mut answer = value::Object::with_capacity(3);
    answer.insert("key", Value::String(Hex::encode(account.key.id())));
    answer.insert("recipient", Value::Bytes(recipient.to_vec()));
    answer.insert("bytes", Value::Bytes(encoded(&wrap, Wrap::encode)));
    fresh.answer(vec![remote::KeyringAnswer::Read {
        key: format!("wrap:{}", Hex::encode(&root)),
        result: Ok(Value::Object(answer)),
    }]);
    deployment.served(&mut fresh);
    published(
        &mut fresh,
        device.holder().public(),
        device.holder().published(),
    );
    acted.ended = u64::from(
        refused
            && substituted
            && unpublished
            && fresh.state().is_some_and(|(unlocked, ..)| !unlocked)
            && fresh.request().is_some(),
    );
    acted.adopted = fresh.adopted();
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

/// docs/spec/sync/keys.yaml, Recovery: the shown recovery code typed back is a mark in the store,
/// its slot never emptied, so the user's other devices still find a synced code; after a restart
/// whose slot answers the code again, none is shown.
pub(super) fn confirmed(entropy: &mut Entropy, dir: &std::path::Path) -> Result<u64, String> {
    let seed = entropy.draw();
    let store = super::blank(dir, "scale-sealer-confirmed").map_err(|error| error.to_string())?;
    let mut keys = Sealing::reopen(&seed, "solo", &store, seed)?;
    let code = Code::fresh(entropy);
    keys.root_with(*code.bytes())?;
    let appends = keys.appends();
    let append = appends.first().ok_or("no account root appended")?;
    let deployment = rooted(append)?;
    let root = deployment.root;
    keys.answer(vec![remote::KeyringAnswer::Appended {
        id: append.id,
        result: deployment.answer().map_err(remote::KeyringRefusal::plain),
    }]);
    deployment.served(&mut keys);
    keys.slotted(&root, Some(*code.bytes()));
    let ended = keys.unlock(&code.text())?;
    let kept = matches!(keys.slot(), None | Some("show"));
    let mut keys = super::restart(keys, &seed, "solo", &store, [3; 32])?;
    deployment.served(&mut keys);
    keys.slotted(&root, Some(*code.bytes()));
    let unshown = keys
        .state()
        .is_some_and(|(unlocked, _, recovery, _)| unlocked && recovery.is_none());
    Ok(u64::from(ended && kept && unshown))
}

/// What the restore seed held: the predecessor found, records queued past the open withheld
/// until its `Remove`, that `Remove` appended once over two turns, and the gate lifted after it;
/// and, for a second restore of the first restored store before that `Remove` lands, the
/// predecessors its open found: the first device and the first restore's both.
pub(super) struct Restored {
    pub(super) found: u64,
    pub(super) withheld: u64,
    pub(super) removes: u64,
    pub(super) lifted: u64,
    pub(super) twice: usize,
}

/// A second restore of the store `again` holds, on a device of its own: how many of `devices` its
/// open found predecessors.
fn twice(
    entropy: &mut Entropy,
    again: KeyringsHeld,
    devices: &[Option<[u8; 32]>],
) -> Result<usize, String> {
    let mut second = Sealing::load(&entropy.draw(), "owner", again)?;
    second.restored(11);
    let mut found = second.predecessors();
    found.retain(|device| devices.contains(&Some(*device)));
    Ok(found.len())
}

/// The predecessors `kept` keeps, the newest record of each device.
fn predecessors(kept: Vec<storage::KeyringPredecessor>) -> Vec<storage::KeyringPredecessor> {
    let mut newest = std::collections::BTreeMap::new();
    for kept in kept {
        newest.insert(kept.device, kept.queued);
    }
    newest
        .into_iter()
        .map(|(device, queued)| storage::KeyringPredecessor { device, queued })
        .collect()
}

/// docs/spec/sync/keys.yaml, Slot: a store restored onto a new device, whose keys were held under
/// the account's first device, unlocked by the account's link code; once unlocked its next turn
/// removes the predecessor before any other append, and a second turn appends nothing more.
#[expect(
    clippy::too_many_lines,
    reason = "one restore seed: the open, the reopen, the second restore and two turns of appends"
)]
pub(super) fn restored(entropy: &mut Entropy, dir: &std::path::Path) -> Result<Restored, String> {
    let account = Account::with(entropy, "owner", 1).map_err(fail)?;
    let root = account.root().map_err(fail)?;
    let Some(Op::Linked {
        key, nonce, sealed, ..
    }) = account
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
    let wrap = seal::wrap(entropy, &root, link.holder().published(), &account.key).map_err(fail)?;
    let mut deployment = deployed(entropy, &account)?;
    let mut held = KeyringsHeld::default();
    account.held(entropy, false, &mut held).map_err(fail)?;
    let restored = KeyringsHeld {
        device: Some(account.device.key()),
        ..copied(&held)
    };
    let seed = entropy.draw();
    let first = KeyringsHeld {
        device: restored.device,
        ..copied(&restored)
    };
    let mut keys = Sealing::load(&seed, "owner", first)?;
    keys.restored(7);
    let kept = keys.kept();
    let kept_device = kept.device;
    let kept = predecessors(kept.predecessors);
    let reopened = KeyringsHeld {
        device: kept_device,
        predecessors: kept.clone(),
        ..copied(&restored)
    };
    let mut keys = Sealing::load(&seed, "owner", reopened)?;
    keys.restored(9);
    let found =
        u64::from(keys.predecessors() == [account.device.key()] && keys.restored_at() == Some(7));
    let twice = twice(
        entropy,
        KeyringsHeld {
            device: kept_device,
            predecessors: kept,
            ..copied(&restored)
        },
        &[kept_device, Some(account.device.key())],
    )?;
    keys.found(&[root]);
    deployment.served(&mut keys);
    let text = code.text();
    keys.unlock(&text)?;
    let asked = format!("link:{}", Hex::encode(&root));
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
    ordered(&mut deployment, &mut keys, appends);
    if !keys.unlock(&text)? {
        return Err("a restored device the link did not unlock".to_owned());
    }
    let withheld = u64::from(keys.withheld() == Some(7));
    let store = super::blank(dir, "scale-sealer-restored").map_err(|error| error.to_string())?;
    let predecessor = account.device.key();
    let removes = |appends: &[remote::KeyringAppend]| -> u64 {
        let count = appends
            .iter()
            .filter_map(|append| match append.args.get("entries") {
                Some(Value::Array(entries)) => Some(entries.clone()),
                _ => None,
            })
            .flatten()
            .filter_map(|entry| match entry {
                Value::Bytes(bytes) => Entry::decode(&mut value::Reader::new(&bytes)).ok(),
                _ => None,
            })
            .filter(|entry| {
                matches!(&entry.body.op, Op::Remove { member } if member.kind == Kind::Device && member.key == predecessor)
            })
            .count();
        u64::try_from(count).unwrap_or(u64::MAX)
    };
    keys.turn(&store)?;
    let first = keys.appends();
    let mut count = removes(&first);
    ordered(&mut deployment, &mut keys, first);
    keys.turn(&store)?;
    let second = keys.appends();
    count += removes(&second);
    ordered(&mut deployment, &mut keys, second);
    keys.turn(&store)?;
    Ok(Restored {
        found,
        withheld,
        removes: count,
        lifted: u64::from(keys.predecessors().is_empty() && keys.withheld().is_none()),
        twice,
    })
}

/// The acts' gates and counted lines, and whether they hold.
#[expect(
    clippy::too_many_lines,
    reason = "one table of acts, each gated on the same counts"
)]
pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut entropy = Entropy::new([23; 32]);
    let mut pass = true;
    for (name, act, bound) in [
        (
            "link a device",
            join as fn(&mut Entropy, usize) -> Result<Acted, String>,
            "flat: the link's Add, the link's Remove, the next Linked, the Labeled, 2 wraps",
        ),
        (
            "reset a device",
            reset,
            "flat: the recovery member's Reset and Remove, then the device's Add, Key, Linked and Labeled, 3 wraps; one generation adopted",
        ),
        (
            "confirm recovery",
            confirm,
            "flat: 0 appends, 0 empties: a mark in the store, the slot kept",
        ),
        (
            "keys offline",
            offline as fn(&mut Entropy, usize) -> Result<Acted, String>,
            "flat: loading online and EMBEDDED_UNHELD offline for a device holding no keys, answered offline for one holding them",
        ),
        (
            "keys refused",
            refused as fn(&mut Entropy, usize) -> Result<Acted, String>,
            "flat: a refusal with no code answered EMBEDDED_REPLICATION, one with a code and refusal answered both",
        ),
        (
            "remove the current device",
            leave,
            "flat: its own Remove, 2 empties",
        ),
        (
            "approve a device by its request",
            approve,
            "flat: the Approved and 1 wrap, then the approved device's Labeled; one generation adopted",
        ),
        (
            "a request of another account, and a forged approval",
            forged,
            "flat: refused EMBEDDED_INVALID_ARGUMENT with 0 appends; the forged approval's device stays locked, 0 generations adopted",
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
            ("restatements", at.restated, at_m.restated),
            ("payload bytes", at.payload, at_m.payload),
            ("rejoin appends", at.rejoined, at_m.rejoined),
            ("framing bytes", at.framing(), at_m.framing()),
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
        let idled = at.idle + at_m.idle;
        pass &= idled == 0;
        lines.push(super::super::gate(
            format!("sealer: keys, {name}, idle restatements"),
            "restatements",
            "devices",
            (2, 11),
            (at.idle, at_m.idle),
            "= 0: a call that waits on moves nothing it reads",
            idled == 0,
        ));
        let adopted = at.adopted == at_m.adopted && at.adopted <= 1;
        pass &= adopted;
        lines.push(super::super::gate(
            format!("sealer: keys, {name}, generations adopted"),
            "generations",
            "devices",
            (2, 11),
            (at.adopted, at_m.adopted),
            "<= 1: one adoption of the generation an act opens",
            adopted,
        ));
        let kept = at.kept == at_m.kept && (at.adopted == 0 || at.kept == 1);
        pass &= kept;
        lines.push(super::super::gate(
            format!("sealer: keys, {name}, wraps kept"),
            "wraps",
            "devices",
            (2, 11),
            (at.kept, at_m.kept),
            "= generations adopted: the wrap each opens is kept, so a restart offline opens it",
            kept,
        ));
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
            "sealer: keys, {name}: at 2 devices {} entries, {} wraps, {} bytes ({} of entries and wraps, {} of ids as hex text, {} of recipients, {} of kinds, {} of framing) in {} appends, {} empties, {} restatements, {} adopted, ended {}; at 11 devices {} entries, {} wraps, {} bytes ({} of entries and wraps, {} of ids as hex text, {} of recipients, {} of kinds, {} of framing) in {} appends, {} empties, {} restatements, {} adopted, ended {}",
            at.entries, at.wraps, at.bytes, at.payload, at.hexed, at.recipients, at.kinds, at.framing(), at.appends, at.empties, at.restated, at.adopted, at.ended,
            at_m.entries, at_m.wraps, at_m.bytes, at_m.payload, at_m.hexed, at_m.recipients, at_m.kinds, at_m.framing(), at_m.appends, at_m.empties, at_m.restated, at_m.adopted, at_m.ended,
        ));
    }
    Ok(pass)
}
