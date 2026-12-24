//! The `sealer` row's trust in rooms: whether a room's trust, changed through another audience's
//! log, hands that room's seat again, and what handing it visits as an audience's members grow
//! tenfold, verified whole or one entry at a time (docs/spec/sync/keys.yaml, Trusted, Anchored;
//! docs/spec/sync/peers.yaml, Room; Principle 7).

use crate::scale::scratch;
use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Wrap};
use seal::{Device, Entropy, SealError};
use storage::{EmbeddedStore, KeyringEntry, KeyringJoin, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::attacks::{Vault, succeed, vault};
use super::needed;
use super::woken::logged;
use super::{Account, Deployment, TABLE, audience, blank, encoded, fail};
use kernel::Sealing;

/// An audience's members at `n` and `10n`.
const SIZES: (u64, u64) = (100, 1_000);

fn added(account: &Account) -> Result<Op, SealError> {
    Ok(Op::Add {
        member: Member {
            kind: Kind::Account,
            key: account.root()?,
        },
        recipient: Some(account.public),
        via: Vec::new(),
        public: None,
    })
}

fn removed(account: &Account) -> Result<Op, SealError> {
    Ok(Op::Remove {
        member: Member {
            kind: Kind::Account,
            key: account.root()?,
        },
    })
}

/// `ops` signed by `device` in its account's place `anchor`, chained from `tip`, which they move.
fn chained(
    tip: &mut Digest,
    (device, anchor): (&Device, Option<&Anchor>),
    ops: Vec<Op>,
) -> Result<Vec<KeyringEntry>, SealError> {
    ops.into_iter()
        .map(|op| {
            let entry = Entry::signed(device, *tip, anchor.cloned(), op)?;
            *tip = entry.digest()?;
            Ok(KeyringEntry {
                bytes: encoded(&entry, Entry::encode),
                recipients: Vec::new(),
            })
        })
        .collect()
}

fn row(at: usize) -> String {
    super::super::store::numbered_id(217, at)
}

/// The accounts of one case: the device's owner, `far`, which rooted a room admitting the
/// owner and `near`, and `near`, which roots the room between them: a via pin through `near` fits
/// only a room naming it (docs/spec/sync/keys.yaml, Trusted).
struct World {
    entropy: Entropy,
    owner: Account,
    near: Account,
    far: Account,
    held: KeyringsHeld,
    opens: Opens,
    /// What the device is told of its rooms before a case's own entries.
    earlier: Vec<(usize, Vec<KeyringEntry>)>,
}

/// When the owner's account opens on the device.
#[derive(Clone, Copy)]
enum Opens {
    /// By the wrap its store holds, before it reads a room.
    Held,
    /// By its wrap's answer, once it holds its rooms.
    Answered,
    /// By the link code it is given, once it holds its rooms (docs/spec/sync/keys.yaml, Linked).
    Linked,
}

/// `wrap` as the deployment answers its read `kind`.
fn wrapped(kind: &str, wrap: &KeyringWrap) -> remote::KeyringAnswer {
    let mut answer = value::Object::with_capacity(3);
    answer.insert("key", Value::String(Hex::encode(&wrap.key)));
    answer.insert("recipient", Value::Bytes(wrap.recipient.to_vec()));
    answer.insert("bytes", Value::Bytes(wrap.bytes.clone()));
    remote::KeyringAnswer::Read {
        key: format!("{kind}:{}", Hex::encode(&wrap.root)),
        result: Ok(Value::Object(answer)),
    }
}

impl World {
    fn new(seed: Digest, others: usize) -> Result<Self, SealError> {
        let mut entropy = Entropy::new(seed);
        let owner = Account::new(&mut entropy, "owner")?;
        let near = Account::with(&mut entropy, "near", others)?;
        let far = Account::new(&mut entropy, "far")?;
        let mut held = KeyringsHeld::default();
        owner.held(&mut entropy, true, &mut held)?;
        near.held(&mut entropy, false, &mut held)?;
        far.held(&mut entropy, false, &mut held)?;
        audience(&mut entropy, &row(0), &far, &[&owner, &near], &mut held)?;
        Ok(Self {
            entropy,
            owner,
            near,
            far,
            held,
            opens: Opens::Held,
            earlier: Vec::new(),
        })
    }

    /// The room `at` that `by` roots with `members`, then `ops` it signs, which the device has not
    /// yet read.
    fn room(
        &mut self,
        at: usize,
        by: Party,
        members: &[Party],
        ops: Vec<Op>,
    ) -> Result<Vec<KeyringEntry>, SealError> {
        let mut held = std::mem::take(&mut self.held);
        let mut entropy = Entropy::new(self.entropy.draw());
        let members: Vec<&Account> = members.iter().map(|member| member(self)).collect();
        let (log, _) = audience(&mut entropy, &row(at), by(self), &members, &mut held)?;
        self.held = held;
        let mut tip = log
            .last()
            .ok_or(SealError::Malformed("an audience with no key"))?
            .digest()?;
        let by = by(self);
        chained(&mut tip, (&by.device, Some(&by.anchor()?)), ops)
    }

    /// The owner's device holding the world's rooms, its account open.
    fn device(&mut self) -> Result<Sealing, String> {
        let root = self.owner.root().map_err(fail)?;
        let mut held = std::mem::take(&mut self.held);
        if matches!(self.opens, Opens::Held) {
            let mut device = Sealing::load(&self.owner.seed, "owner", held)?;
            device.found(&[root]);
            return opened(device);
        }
        let (own, wraps): (Vec<KeyringWrap>, _) = std::mem::take(&mut held.wraps)
            .into_iter()
            .partition(|wrap| wrap.root == root);
        held.wraps = wraps;
        let linked = matches!(self.opens, Opens::Linked);
        let seed = if linked {
            self.entropy.draw()
        } else {
            self.owner.seed
        };
        let log = held.logs.iter().find(|(held, _)| *held == root);
        let entries = log.ok_or("the owner's account log")?.1.clone();
        let mut account = Deployment::new(root, entries);
        let mut device = Sealing::load(&seed, "owner", held)?;
        if device.account() {
            return Err("an account opened before its case opens it".to_owned());
        }
        device.found(&[root]);
        if linked {
            let (code, wrap) = self.link(root, own)?;
            device.unlock(&code)?;
            device.answer(vec![wrapped("link", &wrap)]);
            device.unlock(&code)?;
            account.appended(&mut device);
        } else {
            device.answer(own.iter().map(|wrap| wrapped("wrap", wrap)).collect());
        }
        opened(device)
    }

    /// The owner's link code as its first device shows it, and the account key wrapped to it.
    fn link(
        &mut self,
        root: Digest,
        wraps: Vec<KeyringWrap>,
    ) -> Result<(String, KeyringWrap), String> {
        let mut held = KeyringsHeld::default();
        self.owner
            .held(&mut self.entropy, false, &mut held)
            .map_err(fail)?;
        held.wraps = wraps;
        let mut first = Sealing::load(&self.owner.seed, "owner", held)?;
        first.found(&[root]);
        let (_, code, _, _) = first.state().ok_or("an open account's status")?;
        let code = code.ok_or("an account with no link code")?;
        let link = seal::Code::decode(&code)
            .ok_or("a link code that does not read")?
            .member(&root, Kind::Link)
            .map_err(fail)?;
        let public = link.holder().published();
        let wrap = seal::wrap(&mut self.entropy, &root, public, &self.owner.key).map_err(fail)?;
        let wrap = KeyringWrap {
            root,
            key: *self.owner.key.id(),
            member: link.key(),
            recipient: *link.holder().public(),
            bytes: encoded(&wrap, Wrap::encode),
        };
        Ok((code, wrap))
    }

    /// Whether the far room's trust was `trusted` already, and whether it is, its seat handed
    /// again, once room `at` is told `entries`.
    fn told(
        mut self,
        at: usize,
        entries: Vec<KeyringEntry>,
        trusted: bool,
    ) -> Result<(u64, u64), String> {
        let far = row(0);
        let mut device = self.device()?;
        for (at, entries) in std::mem::take(&mut self.earlier) {
            device.extend((TABLE, &row(at)), entries);
        }
        device.reseated((TABLE, &far));
        let before = device.trusts((TABLE, &far)) == trusted;
        if device.reseated((TABLE, &far)) {
            return Err("a room nothing touched is handed again".to_owned());
        }
        device.extend((TABLE, &row(at)), entries);
        let after = device.trusts((TABLE, &far)) == trusted;
        Ok((
            u64::from(before),
            u64::from(after && device.reseated((TABLE, &far))),
        ))
    }
}

fn opened(device: Sealing) -> Result<Sealing, String> {
    if device.account() {
        Ok(device)
    } else {
        Err("an account its case did not open".to_owned())
    }
}

/// Which of a world's accounts a room names.
type Party = fn(&World) -> &Account;

/// The entry that moves an account: [`added`] or [`removed`].
type Move = fn(&Account) -> Result<Op, SealError>;

const fn owner(world: &World) -> &Account {
    &world.owner
}

const fn near(world: &World) -> &Account {
    &world.near
}

const fn far(world: &World) -> &Account {
    &world.far
}

/// The owner adds the far room's owner to a room of its own.
fn vouched() -> Result<(u64, u64), String> {
    let mut world = World::new([103; 32], 0).map_err(fail)?;
    let ops = vec![added(&world.far).map_err(fail)?];
    let entries = world.room(1, owner, &[], ops).map_err(fail)?;
    world.told(1, entries, true)
}

/// As [`vouched`], the owner's account opening as `opens` says once the device holds both rooms.
fn vouched_late(opens: Opens) -> Result<(u64, u64), String> {
    let mut world = World::new([112; 32], 0).map_err(fail)?;
    world.opens = opens;
    let ops = vec![added(&world.far).map_err(fail)?];
    let entries = world.room(1, owner, &[], ops).map_err(fail)?;
    world.told(1, entries, true)
}

/// The owner added the far room's owner to a keyless room, then removed it, in entries read before
/// a link opens its account: the pin outlives the `Remove`, and the room's next entry gives it. The
/// owner's own is given before, by another keyless room.
fn vouched_before() -> Result<(u64, u64), String> {
    let mut world = World::new([113; 32], 0).map_err(fail)?;
    world.opens = Opens::Linked;
    let anchor = world.owner.anchor().map_err(fail)?;
    let mut told = Vec::new();
    for (at, read) in [
        (2, Vec::new()),
        (1, vec![added(&world.far), removed(&world.far)]),
    ] {
        let room = needed::keyless(&world.owner, &row(at), &mut world.held).map_err(fail)?;
        let read = read.into_iter().collect::<Result<_, _>>().map_err(fail)?;
        let next = vec![added(&world.near).map_err(fail)?];
        let mut tip = room.head()?;
        let signer = (&world.owner.device, Some(&anchor));
        let read = chained(&mut tip, signer, read).map_err(fail)?;
        told.push((at, chained(&mut tip, signer, next).map_err(fail)?));
        let (_, log) = world.held.logs.last_mut().ok_or("the keyless room")?;
        log.extend(read);
    }
    let (at, next) = told.pop().ok_or("the keyless room")?;
    world.earlier = told;
    world.told(at, next, true)
}

/// The owner adds the account that admitted the far room's owner beside it to a room of its own.
fn vouched_via() -> Result<(u64, u64), String> {
    let mut world = World::new([104; 32], 0).map_err(fail)?;
    world
        .room(2, near, &[owner, far], Vec::new())
        .map_err(fail)?;
    let ops = vec![added(&world.near).map_err(fail)?];
    let entries = world.room(1, owner, &[], ops).map_err(fail)?;
    world.told(1, entries, true)
}

/// A room between them admits, or removes, the account `moved` names.
fn between(
    seed: Digest,
    members: &[Party],
    (op, moved): (Move, Party),
    trusted: bool,
) -> Result<(u64, u64), String> {
    let mut world = World::new(seed, 0).map_err(fail)?;
    world.room(1, owner, &[near], Vec::new()).map_err(fail)?;
    let ops = vec![op(moved(&world)).map_err(fail)?];
    let entries = world.room(2, near, members, ops).map_err(fail)?;
    world.told(2, entries, trusted)
}

/// A room between them admits the far room's owner in entries read before its first `Key`, which
/// admits them (docs/spec/sync/keys.yaml, Generation).
fn first_key() -> Result<(u64, u64), String> {
    let mut world = World::new([111; 32], 0).map_err(fail)?;
    world.room(1, owner, &[near], Vec::new()).map_err(fail)?;
    world
        .room(2, near, &[owner, far], Vec::new())
        .map_err(fail)?;
    let (_, log) = world.held.logs.last_mut().ok_or("the room between")?;
    let key = log.split_off(log.len() - 1);
    world.told(2, key, true)
}

/// A device its account removed added the far room's owner to a keyless room between them, which
/// that account's next `Anchor` there voids (docs/spec/sync/keys.yaml, Anchored).
fn voided() -> Result<(u64, u64), String> {
    let mut world = World::new([109; 32], 1).map_err(fail)?;
    world.room(1, owner, &[near], Vec::new()).map_err(fail)?;
    let (entries, rest) = keyless(&mut world).map_err(fail)?;
    world.held.logs.push(entries);
    world.told(2, rest, false)
}

type Logged = (Digest, Vec<KeyringEntry>);

fn keyless(world: &mut World) -> Result<(Logged, Vec<KeyringEntry>), SealError> {
    let near = &world.near;
    let (_, lost) = near
        .added
        .first()
        .ok_or(SealError::Malformed("an account of one device"))?;
    let (standing, root) = (near.anchor()?, near.root()?);
    let mut tip = [0; 32];
    let mut entries = chained(
        &mut tip,
        (&near.device, Some(&standing)),
        vec![Op::Root {
            name: Name::Row {
                table: TABLE.to_owned(),
                row: row(2),
                keyed: false,
            },
            member: Member {
                kind: Kind::Account,
                key: root,
            },
            public: None,
        }],
    )?;
    let rooted = tip;
    entries.extend(chained(
        &mut tip,
        (&near.device, Some(&standing)),
        vec![added(&world.owner)?],
    )?);
    entries.extend(chained(
        &mut tip,
        (lost, Some(&standing)),
        vec![added(&world.far)?],
    )?);
    let mut place = standing.tip;
    let gone = chained(
        &mut place,
        (&near.device, None),
        vec![Op::Remove {
            member: Member {
                kind: Kind::Device,
                key: lost.key(),
            },
        }],
    )?;
    world
        .held
        .logs
        .iter_mut()
        .find(|(held, _)| *held == root)
        .ok_or(SealError::Malformed("an account with no log"))?
        .1
        .extend(gone);
    let moved = Anchor {
        length: standing.length + 1,
        tip: place,
    };
    let rest = chained(&mut tip, (&near.device, Some(&moved)), vec![Op::Anchor])?;
    Ok(((rooted, entries), rest))
}

/// How a room's `n` members reach the device that admitted them.
#[derive(Clone, Copy)]
enum Told {
    /// Their accounts read at once, by a room waiting on them.
    Met,
    /// Each an entry verified alone, by a device that owes nothing.
    Added,
    /// All of them verified at once, over a debt the device owes for each.
    Together,
    /// As `Added`, to a keyless room.
    Keyless,
    /// As many `Anchor`s of a keyless room of `n` members, each verified alone and voiding nothing.
    Anchored,
    /// Each removed by an entry verified alone.
    Removed,
    /// Removed by entries verified at once.
    Cleared,
}

/// Refuses a case whose room does not end naming `expected` of `others` current members.
fn stand(device: &Sealing, row: &str, others: &[Account], expected: usize) -> Result<(), String> {
    let standing = others
        .iter()
        .filter_map(|other| other.root().ok())
        .filter(|root| {
            device
                .names((TABLE, row), root)
                .is_some_and(|(rooted, _)| rooted)
        })
        .count();
    if standing == expected {
        Ok(())
    } else {
        Err(format!("{standing} members stand, not {expected}"))
    }
}

/// What handing the seats an audience's `n` members change visits, a member.
fn leaned(told: Told, n: u64) -> Result<u64, String> {
    let count = usize::try_from(n).unwrap_or(usize::MAX);
    let Vault {
        mut entropy,
        owner,
        others,
        mut held,
        deployment,
        ..
    } = vault([110; 32], &row(0), count)?;
    if matches!(told, Told::Met) {
        let answers = others
            .iter()
            .map(|other| logged(other, &held))
            .collect::<Result<_, _>>()?;
        let accounts: Vec<Digest> = others
            .iter()
            .map(Account::root)
            .collect::<Result<_, _>>()
            .map_err(fail)?;
        held.logs.retain(|(root, _)| !accounts.contains(root));
        let mut device = Sealing::load(&owner.seed, "owner", held)?;
        let before = device.leaned();
        device.answer(answers);
        stand(&device, &row(0), &others, count)?;
        return Ok((device.leaned() - before) / n.max(1));
    }
    let ops: Vec<Op> = others
        .iter()
        .map(match told {
            Told::Removed | Told::Cleared => removed,
            Told::Met | Told::Added | Told::Together | Told::Keyless | Told::Anchored => added,
        })
        .collect::<Result<_, _>>()
        .map_err(fail)?;
    let (at, mut tip) = if matches!(told, Told::Removed | Told::Cleared) {
        (0, deployment.head()?)
    } else if matches!(told, Told::Keyless | Told::Anchored) {
        held.logs.retain(|(root, _)| *root != deployment.root);
        let room = needed::keyless(&owner, &row(1), &mut held).map_err(fail)?;
        (1, room.head()?)
    } else {
        held.logs.retain(|(root, _)| *root != deployment.root);
        let (log, _) = audience(&mut entropy, &row(1), &owner, &[], &mut held).map_err(fail)?;
        let last = log.last().ok_or("an audience with no key")?;
        (1, last.digest().map_err(fail)?)
    };
    let anchor = owner.anchor().map_err(fail)?;
    let signer = (&owner.device, Some(&anchor));
    let mut entries = chained(&mut tip, signer, ops).map_err(fail)?;
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    if matches!(told, Told::Anchored) {
        device.extend((TABLE, &row(at)), entries);
        entries = chained(&mut tip, signer, vec![Op::Anchor; count]).map_err(fail)?;
    }
    if matches!(told, Told::Together) {
        for at in 0..count {
            let user = format!("user{at}");
            device.owe(
                (TABLE, &row(2)),
                &user,
                (super::MEMBERS, &row(3 + at)),
                false,
            );
        }
    }
    let before = device.leaned();
    if matches!(told, Told::Together | Told::Cleared) {
        device.extend((TABLE, &row(at)), entries);
    } else {
        for entry in entries {
            device.extend((TABLE, &row(at)), vec![entry]);
        }
    }
    stand(&device, &row(at), &others, if at == 1 { count } else { 0 })?;
    Ok((device.leaned() - before) / n.max(1))
}

/// What moves once this account left the rooms of [`left`].
#[derive(Clone, Copy)]
enum Since {
    /// It vouches for the account that admitted it to them.
    Vouched,
    /// The log of an account still in them grows.
    Grown,
    /// A room that account admits it to is judged.
    Judged,
}

/// How the rooms of [`left`] stop being shared.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Parted {
    /// Each removes this account, the near account still in it.
    Removed,
    /// Each is rooted again without the near account, this one still in it.
    LeftOut,
}

/// The anchor of `account`'s first key, which its log holds before it grows.
fn keyed(account: &Account) -> Result<Anchor, SealError> {
    let key = (account.log.get(1)).ok_or(SealError::Malformed("an account with no key"))?;
    Ok(Anchor {
        length: 2,
        tip: key.digest()?,
    })
}

/// An entry of `by` past the whole of `prior`, adding `late`, which lets a root stating that length
/// leave `by` out (docs/spec/sync/keys.yaml, Succeeded).
fn apart(
    prior: &[Entry],
    by: &Account,
    late: &Account,
    held: &mut KeyringsHeld,
) -> Result<(), SealError> {
    let (first, last) = prior
        .first()
        .zip(prior.last())
        .ok_or(SealError::Malformed("an audience with no root"))?;
    let (root, mut tip) = (first.digest()?, last.digest()?);
    let ops = vec![added(late)?];
    let entries = chained(&mut tip, (&by.device, Some(&keyed(by)?)), ops)?;
    for (_, log) in held.logs.iter_mut().filter(|(log, _)| *log == root) {
        log.extend(entries.iter().cloned());
    }
    Ok(())
}

impl World {
    /// Room `at`, `by` rooting it with `members`, then rooted again by the far account with this one
    /// alone, the near account left out.
    fn left_out(
        &mut self,
        at: usize,
        by: Party,
        members: &[Party],
        late: &Account,
    ) -> Result<(), String> {
        let mut held = std::mem::take(&mut self.held);
        let mut entropy = Entropy::new(self.entropy.draw());
        let members: Vec<&Account> = members.iter().map(|member| member(self)).collect();
        let (prior, _) =
            audience(&mut entropy, &row(at), by(self), &members, &mut held).map_err(fail)?;
        apart(&prior, &self.near, late, &mut held).map_err(fail)?;
        succeed(
            &mut entropy,
            (&row(at), false),
            (&self.far, &self.owner),
            (&prior, &[]),
            &mut held,
        )?;
        self.held = held;
        Ok(())
    }
}

/// What `since` visits once `n` rooms this account shared with the near one have each `parted`
/// (docs/spec/sync/keys.yaml, Trusted; docs/spec/sync/peers.yaml, Room).
fn left(since: Since, parted: Parted, n: u64) -> Result<u64, String> {
    let count = usize::try_from(n).unwrap_or(usize::MAX);
    let mut world = World::new([114; 32], 0).map_err(fail)?;
    let (by, members): (Party, &[Party]) = match since {
        Since::Vouched => (near, &[owner, far]),
        Since::Grown | Since::Judged => (far, &[owner, near]),
    };
    let late = Account::new(&mut world.entropy, "late").map_err(fail)?;
    (late.held(&mut world.entropy, false, &mut world.held)).map_err(fail)?;
    let mut told = Vec::with_capacity(count);
    for at in 2..count + 2 {
        let entries = match parted {
            Parted::Removed => {
                let ops = vec![removed(&world.owner).map_err(fail)?];
                world.room(at, by, members, ops).map_err(fail)?
            }
            Parted::LeftOut => {
                world.left_out(at, by, members, &late)?;
                Vec::new()
            }
        };
        told.push((at, entries));
    }
    let ops = vec![added(&world.far).map_err(fail)?];
    let trusted = world.room(count + 2, owner, &[], ops).map_err(fail)?;
    let vouch = match since {
        Since::Vouched => {
            let ops = vec![added(&world.near).map_err(fail)?];
            world.room(1, owner, &[], ops)
        }
        Since::Judged => world.room(1, near, &[owner], Vec::new()),
        Since::Grown => Ok(Vec::new()),
    }
    .map_err(fail)?;
    let whole = logged(&world.near, &world.held)?;
    if matches!(since, Since::Grown) {
        let root = world.near.root().map_err(fail)?;
        for (_, entries) in world.held.logs.iter_mut().filter(|(log, _)| *log == root) {
            entries.pop();
        }
    }
    let gone = match parted {
        Parted::Removed => &world.owner,
        Parted::LeftOut => &world.near,
    };
    let gone = gone.root().map_err(fail)?;
    let mut device = world.device()?;
    device.extend((TABLE, &row(count + 2)), trusted);
    for (at, entries) in told {
        device.extend((TABLE, &row(at)), entries);
        if !matches!(device.names((TABLE, &row(at)), &gone), Some((false, _))) {
            return Err(format!("room {at} still names the account gone from it"));
        }
    }
    let before = (device.leaned(), device.trusting());
    match since {
        Since::Vouched => device.extend((TABLE, &row(1)), vouch),
        Since::Grown => {
            device.answer(vec![whole]);
        }
        Since::Judged => {
            if device.trusts((TABLE, &row(1))) {
                return Err("a room of an account nothing vouches for is trusted".to_owned());
            }
            return Ok(device.trusting() - before.1);
        }
    }
    Ok(device.leaned() - before.0)
}

/// A room `by` admits this account to again, once the far account's room removed it: whether it is
/// untrusted before the owner vouches for `by`, and whether it is trusted after, its seat handed
/// again (docs/spec/sync/keys.yaml, Trusted).
fn readmitted(by: Party) -> Result<(u64, u64), String> {
    let mut world = World::new([115; 32], 0).map_err(fail)?;
    let mut held = std::mem::take(&mut world.held);
    let mut entropy = Entropy::new(world.entropy.draw());
    let (log, _) = audience(
        &mut entropy,
        &row(2),
        &world.far,
        &[&world.owner, &world.near],
        &mut held,
    )
    .map_err(fail)?;
    world.held = held;
    let mut tip = (log.last().ok_or("an audience with no key")?.digest()).map_err(fail)?;
    let mut signed = |by: &Account, op: Op| {
        let anchor = by.anchor()?;
        chained(&mut tip, (&by.device, Some(&anchor)), vec![op])
    };
    let gone = signed(&world.far, removed(&world.owner).map_err(fail)?).map_err(fail)?;
    let back = signed(by(&world), added(&world.owner).map_err(fail)?).map_err(fail)?;
    let ops = vec![added(by(&world)).map_err(fail)?];
    let vouch = world.room(1, owner, &[], ops).map_err(fail)?;
    let own = world.owner.root().map_err(fail)?;
    let mut device = world.device()?;
    let name = row(2);
    device.reseated((TABLE, &name));
    for (entries, stands) in [(gone, false), (back, true)] {
        device.extend((TABLE, &name), entries);
        if !device.reseated((TABLE, &name)) {
            return Err("a room this account left or entered is not handed".to_owned());
        }
        if !matches!(device.names((TABLE, &name), &own), Some((at, _)) if at == stands) {
            return Err("a room that does not name this account as it was told".to_owned());
        }
    }
    let before = !device.trusts((TABLE, &name));
    device.extend((TABLE, &row(1)), vouch);
    let after = device.trusts((TABLE, &name)) && device.reseated((TABLE, &name));
    Ok((u64::from(!before), u64::from(after)))
}

/// What removing an account from one room visits while it stands admitting this one to `n` others,
/// this account having vouched for it, so none of their trust moves (docs/spec/sync/keys.yaml,
/// Trusted).
fn settled(n: u64) -> Result<u64, String> {
    let count = usize::try_from(n).unwrap_or(usize::MAX);
    let mut world = World::new([116; 32], 0).map_err(fail)?;
    for at in 2..count + 2 {
        world.room(at, near, &[owner], Vec::new()).map_err(fail)?;
    }
    let ops = vec![
        added(&world.near).map_err(fail)?,
        removed(&world.near).map_err(fail)?,
    ];
    let mut entries = world.room(1, owner, &[], ops).map_err(fail)?;
    let gone = entries.split_off(1);
    let mut device = world.device()?;
    device.extend((TABLE, &row(1)), entries);
    let trusted = |device: &Sealing| device.trusts((TABLE, &row(2)));
    let (stood, before) = (trusted(&device), device.leaned());
    device.extend((TABLE, &row(1)), gone);
    if !stood || !trusted(&device) {
        return Err("a room of an account this one vouched for is untrusted".to_owned());
    }
    Ok(device.leaned() - before)
}

/// What a room that vouches for the near account is then told.
#[derive(Clone, Copy)]
enum Ended {
    /// The far account removes this one or the near one.
    Removed(Party),
    /// A member this account vouches for by no act of its own removes the near account and adds it
    /// again.
    Readded,
    /// That member roots the room without the near account, whose entry past the length it states
    /// it holds against it, and adds it again (docs/spec/sync/keys.yaml, Succeeded).
    LeftOut,
    /// That member roots the room so and adds nobody.
    Rooted,
}

/// The near account's room, trusted through a room the far account, vouched for, admitted it to
/// beside this one: whether it is untrusted before that room, rooted again when `again`, is told
/// `ended`, and whether it is after, its seat handed again (docs/spec/sync/keys.yaml, Trusted,
/// Succeeded).
fn ended(again: bool, ended: Ended) -> Result<(u64, u64), String> {
    let mut world = World::new([117; 32], 0).map_err(fail)?;
    let mut entropy = Entropy::new(world.entropy.draw());
    let other = Account::new(&mut entropy, "other").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    for (account, own) in [
        (&world.owner, true),
        (&world.near, false),
        (&world.far, false),
        (&other, false),
    ] {
        account.held(&mut entropy, own, &mut held).map_err(fail)?;
    }
    let name = row(2);
    let members = [&world.owner, &world.near, &other];
    let (prior, _) =
        audience(&mut entropy, &name, &world.far, &members, &mut held).map_err(fail)?;
    let mut tip = (prior.last().ok_or("an audience with no key")?.digest()).map_err(fail)?;
    let left = matches!(ended, Ended::LeftOut | Ended::Rooted);
    if left {
        let late = Account::new(&mut entropy, "late").map_err(fail)?;
        late.held(&mut entropy, false, &mut held).map_err(fail)?;
        apart(&prior, &world.near, &late, &mut held).map_err(fail)?;
    }
    if again {
        let (by, with) = if left {
            (&other, vec![&world.far])
        } else {
            (&world.near, vec![&world.far, &other])
        };
        succeed(
            &mut entropy,
            (&name, false),
            (by, &world.owner),
            (&prior, &with),
            &mut held,
        )?;
        let newest = held.logs.last().and_then(|(_, entries)| entries.last());
        tip = super::decoded(&newest.ok_or("a successor with no entry")?.bytes)?
            .digest()
            .map_err(fail)?;
    }
    world.held = held;
    let (by, gone, ops) = match ended {
        Ended::Removed(gone) => (
            &world.far,
            gone(&world),
            vec![removed(gone(&world)).map_err(fail)?],
        ),
        Ended::Readded => (
            &other,
            &world.near,
            vec![
                removed(&world.near).map_err(fail)?,
                added(&world.near).map_err(fail)?,
            ],
        ),
        Ended::LeftOut => (&other, &world.near, vec![added(&world.near).map_err(fail)?]),
        Ended::Rooted => (&other, &world.near, Vec::new()),
    };
    let stands = matches!(ended, Ended::Readded | Ended::LeftOut);
    let anchor = by.anchor().map_err(fail)?;
    let told = chained(&mut tip, (&by.device, Some(&anchor)), ops).map_err(fail)?;
    let (length, root) = (told.len(), gone.root().map_err(fail)?);
    let theirs = row(3);
    world
        .room(3, near, &[owner, far], Vec::new())
        .map_err(fail)?;
    let ops = vec![added(&world.far).map_err(fail)?];
    let vouch = world.room(1, owner, &[], ops).map_err(fail)?;
    let mut device = world.device()?;
    device.extend((TABLE, &row(1)), vouch);
    device.reseated((TABLE, &theirs));
    let untrusted = !device.trusts((TABLE, &theirs));
    device.extend((TABLE, &name), Vec::new());
    let (_, before) = device.held_length((TABLE, &name));
    if left && !matches!(device.names((TABLE, &name), &root), Some((false, _))) {
        return Err("a room rooted without an account still names it".to_owned());
    }
    device.extend((TABLE, &name), told);
    let (_, after) = device.held_length((TABLE, &name));
    let named = device.names((TABLE, &name), &root);
    if after - before != u64::try_from(length).unwrap_or(u64::MAX)
        || !matches!(named, Some((at, _)) if at == stands)
    {
        return Err("a room that did not take the entries it was told".to_owned());
    }
    let ended = !device.trusts((TABLE, &theirs)) && device.reseated((TABLE, &theirs));
    Ok((u64::from(untrusted), u64::from(ended)))
}

/// The token a filed join of [`joined`] names.
const TOKEN: &str = "join";

/// The deployment's answer to the escrow of [`TOKEN`]: the invite of the audience of `row`, whose
/// root is `root`.
fn escrow(root: Digest, row: &str) -> remote::KeyringAnswer {
    let mut escrow = value::Object::with_capacity(5);
    escrow.insert("root", Value::String(Hex::encode(&root)));
    escrow.insert("invite", Value::String(Hex::encode(&[9; 32])));
    escrow.insert("table", Value::String(TABLE.to_owned()));
    escrow.insert("row", Value::String(row.to_owned()));
    escrow.insert("admitted", Value::Boolean(false));
    remote::KeyringAnswer::Read {
        key: format!("escrow:{TOKEN}"),
        result: Ok(Value::Object(escrow)),
    }
}

/// What the deployment tells a device of its join.
#[derive(Clone, Copy)]
enum Heard<'a> {
    /// The join's escrow names this root, for this row.
    Escrow(Digest, &'a str),
    /// This row's ring is rooted here.
    Ring(&'a str, Digest),
    /// The escrow is refused, so the next turn forgets the join (docs/spec/sync/keys.yaml, Join).
    Refused,
}

/// How many sources ask the entries of the root `at` by its join's token and how many without it
/// once the device heard each of `heard` in turn, and whether every read it then handed is one its
/// source asks (docs/spec/sync/sealer.yaml, Asked; docs/spec/sync/keys.yaml, Invited).
fn joined(
    store: &EmbeddedStore,
    heard: &[Heard<'_>],
    at: Digest,
) -> Result<((usize, usize), bool), String> {
    let mut entropy = Entropy::new([109; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    let invitation = seal::Invitation::fresh(&mut entropy);
    held.joins.push(KeyringJoin {
        token: TOKEN.to_owned(),
        text: invitation.text(&owner.root().map_err(fail)?),
        filed: true,
    });
    let mut device = Sealing::load(&owner.seed, "owner", held)?;
    for each in heard {
        let answer = match *each {
            Heard::Escrow(root, row) => escrow(root, row),
            Heard::Ring(row, root) => {
                let mut ring = value::Object::with_capacity(1);
                let roots = vec![Value::String(Hex::encode(&root))];
                ring.insert("roots", Value::Array(roots));
                remote::KeyringAnswer::Read {
                    key: format!("ring:{TABLE}:{row}"),
                    result: Ok(Value::Object(ring)),
                }
            }
            Heard::Refused => remote::KeyringAnswer::Read {
                key: format!("escrow:{TOKEN}"),
                result: Err(remote::KeyringRefusal::plain("refused".to_owned())),
            },
        };
        device.answer(vec![answer]);
        if matches!(each, Heard::Refused) {
            device.turn(store)?;
        }
        device.reads();
    }
    Ok((device.joining(&at, TOKEN), device.handed_whole()))
}

/// Whether a join whose escrow names another root than it did, or that ends, leaves no read as it
/// stood: every row's audience holding a root reads it by the token of the join whose escrow names
/// it, and by none once the escrow names another or the join ends.
fn rejoined(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = scratch(None, "trusts");
    let store = blank(&dir, "scale-sealer-rejoined").map_err(|error| error.to_string())?;
    let (first, second, third) = (row(1), row(2), row(3));
    let (one, two) = ([1; 32], [2; 32]);
    let moved = [
        Heard::Escrow(one, &first),
        Heard::Escrow(two, &second),
        Heard::Escrow(one, &second),
        Heard::Refused,
    ];
    let shared = [
        Heard::Escrow(one, &first),
        Heard::Escrow(two, &second),
        Heard::Escrow(one, &third),
        Heard::Refused,
    ];
    let refiled = [
        Heard::Escrow(two, &second),
        Heard::Escrow(one, &first),
        Heard::Ring(&second, one),
        Heard::Refused,
    ];
    let mut held = true;
    for (case, heard, expected) in [
        ("its root's reads name its token", &moved[..1], 1),
        ("a root it left is read by it no more", &moved[..2], 0),
        (
            "a root another row's audience holds is read by it",
            &moved[..3],
            1,
        ),
        (
            "a root another row's audience holds is read by it no more once it ends",
            &moved[..],
            0,
        ),
        (
            "a root its row and another's hold is read by it for both",
            &shared[..3],
            2,
        ),
        (
            "a root its row and another's hold is read by it for neither once it ends",
            &shared[..],
            0,
        ),
        (
            "its root, filed since under another row too, is read by it for both",
            &refiled[..3],
            2,
        ),
        (
            "its root, filed since under another row too, is read by it for neither once it ends",
            &refiled[..],
            0,
        ),
    ] {
        let ((named, bare), whole) = joined(&store, heard, one)?;
        let holds = whole && named == expected && (expected == 0 || bare == 0);
        lines.push(super::super::gate(
            format!("sealer: a join's escrow answered, {case}"),
            "handed",
            "sources asking by its token",
            (1, 1),
            (named as u64, named as u64),
            &format!("= {expected}"),
            holds,
        ));
        held &= holds;
    }
    Ok(held)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let handing = handed(lines)?;
    let rejoining = rejoined(lines)?;
    Ok(visited(lines)? && handing && rejoining)
}

/// Whether each room whose trust moves is handed again.
fn handed(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut held = true;
    for (item, (before, after)) in [
        (
            "sealer: a room trusted once its owner is vouched for",
            vouched()?,
        ),
        (
            "sealer: a room trusted once its owner is vouched for, read before this account opens",
            vouched_late(Opens::Answered)?,
        ),
        (
            "sealer: a room trusted once its owner is vouched for, read before a link opens this account",
            vouched_late(Opens::Linked)?,
        ),
        (
            "sealer: a room trusted once a keyless room its owner was added to and removed from, read before a link opens this account, is told its next entry",
            vouched_before()?,
        ),
        (
            "sealer: a room trusted once the account that admitted its owner is vouched for",
            vouched_via()?,
        ),
        (
            "sealer: a room trusted once a trusted account admits its owner",
            between([105; 32], &[owner], (added, far), true)?,
        ),
        (
            "sealer: a room trusted once the first key of a room admitting its owner is read",
            first_key()?,
        ),
        (
            "sealer: a room trusted once a trusted account admits this one beside its owner",
            between([106; 32], &[far], (added, owner), true)?,
        ),
        (
            "sealer: a room no longer trusted once its owner is removed beside this account",
            between([107; 32], &[owner, far], (removed, far), false)?,
        ),
        (
            "sealer: a room no longer trusted once this account is removed beside its owner",
            between([108; 32], &[owner, far], (removed, owner), false)?,
        ),
        (
            "sealer: a room no longer trusted once an anchor voids its owner's admission",
            voided()?,
        ),
        (
            "sealer: a room this account was removed from and added to again, trusted once its owner is vouched for",
            readmitted(far)?,
        ),
        (
            "sealer: a room this account was removed from and added to again by another member, trusted once that member is vouched for",
            readmitted(near)?,
        ),
        (
            "sealer: a room no longer trusted once the room that vouched for its owner, rooted again since, removes this account",
            ended(true, Ended::Removed(owner))?,
        ),
        (
            "sealer: a room no longer trusted once the room that vouched for its owner, rooted again since, removes that owner",
            ended(true, Ended::Removed(near))?,
        ),
        (
            "sealer: a room no longer trusted once the room that vouched for its owner, rooted again since, removes that owner and a member not vouched for adds it again",
            ended(true, Ended::Readded)?,
        ),
        (
            "sealer: a room no longer trusted once the room that vouched for its owner removes that owner and a member not vouched for adds it again",
            ended(false, Ended::Readded)?,
        ),
        (
            "sealer: a room no longer trusted once the room that vouched for its owner is rooted again without that owner and a member not vouched for adds it again",
            ended(true, Ended::LeftOut)?,
        ),
        (
            "sealer: a room no longer trusted once the room that vouched for its owner is rooted again without that owner",
            ended(true, Ended::Rooted)?,
        ),
    ] {
        let holds = (before, after) == (0, 1);
        lines.push(super::super::gate(
            item,
            "handed",
            "before its event, then after",
            (1, 1),
            (before, after),
            "0 then 1",
            holds,
        ));
        held &= holds;
    }
    Ok(held)
}

/// What handing them visits, a member.
fn visited(lines: &mut Vec<String>) -> Result<bool, String> {
    let mut held = true;
    let left = |since, parted| -> Result<(u64, u64), String> {
        Ok((left(since, parted, SIZES.0)?, left(since, parted, SIZES.1)?))
    };
    for (item, counts) in [
        (
            "sealer: the rooms touched vouching for an account once the n rooms it admitted this one to removed it",
            left(Since::Vouched, Parted::Removed)?,
        ),
        (
            "sealer: the rooms touched vouching for an account once the n rooms it admitted this one to are rooted again without it",
            left(Since::Vouched, Parted::LeftOut)?,
        ),
        (
            "sealer: the rooms touched as an account's log grows once the n rooms shared with it removed this one",
            left(Since::Grown, Parted::Removed)?,
        ),
        (
            "sealer: the rooms touched as an account's log grows once the n rooms shared with it are rooted again without it",
            left(Since::Grown, Parted::LeftOut)?,
        ),
        (
            "sealer: the rooms walked judging an account's room once the n rooms shared with it removed this one",
            left(Since::Judged, Parted::Removed)?,
        ),
        (
            "sealer: the rooms walked judging an account's room once the n rooms shared with it are rooted again without it",
            left(Since::Judged, Parted::LeftOut)?,
        ),
        (
            "sealer: the rooms touched removing from one room an account that admitted this one to n others and that it vouched for",
            (settled(SIZES.0)?, settled(SIZES.1)?),
        ),
    ] {
        let holds = counts.0 > 0 && counts.1 <= 2 * counts.0;
        lines.push(super::super::gate(
            item, "visited", "an event", SIZES, counts, "<= 2x", holds,
        ));
        held &= holds;
    }
    for (item, told) in [
        (
            "sealer: the rooms n members' admissions touch, their accounts read at once",
            Told::Met,
        ),
        (
            "sealer: the rooms n members' admissions touch, one at a time",
            Told::Added,
        ),
        (
            "sealer: the rooms and debts n members' admissions touch, at once",
            Told::Together,
        ),
        (
            "sealer: the rooms n members' admissions touch, one at a time, keyless",
            Told::Keyless,
        ),
        (
            "sealer: the rooms n anchors of n members touch, one at a time, voiding none",
            Told::Anchored,
        ),
        (
            "sealer: the rooms n members' removals touch, one at a time",
            Told::Removed,
        ),
        (
            "sealer: the rooms n members' removals touch, at once",
            Told::Cleared,
        ),
    ] {
        let counts = (leaned(told, SIZES.0)?, leaned(told, SIZES.1)?);
        let holds = if matches!(told, Told::Anchored) {
            counts == (0, 0)
        } else {
            counts.0 > 0 && counts.1 <= 2 * counts.0
        };
        lines.push(super::super::gate(
            item,
            "visited",
            "a member",
            SIZES,
            counts,
            if matches!(told, Told::Anchored) {
                "= 0"
            } else {
                "<= 2x"
            },
            holds,
        ));
        held &= holds;
    }
    Ok(held)
}
