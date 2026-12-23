//! The `sealer` row's trust in rooms: whether a room's trust, changed through another audience's
//! log, hands that room's seat again, and what handing it visits as an audience's members grow
//! tenfold, verified whole or one entry at a time (docs/spec/sync/keys.yaml, Trusted, Anchored;
//! docs/spec/sync/peers.yaml, Room; Principle 7).

use seal::layout::{Anchor, Entry, Kind, Member, Name, Op, Wrap};
use seal::{Device, Entropy, SealError};
use storage::{EmbeddedStore, KeyringEntry, KeyringJoin, KeyringWrap, KeyringsHeld};
use value::{Digest, Hex, Value};

use super::attacks::{Vault, vault};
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
    let dir = std::env::temp_dir().join("device-harness");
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
