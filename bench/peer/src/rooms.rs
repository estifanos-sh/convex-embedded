//! `rooms`: one room's streams between devices of different accounts, each a real device key and,
//! where a row needs one, a real store, every message carried as the bytes `Stream::encode` writes
//! and the far end's `Stream::bytes` reads (docs/spec/sync/peers.yaml, Room, Signed, Projected,
//! Forked; docs/spec/sync/keys.yaml, Added; docs/spec/storage/durability.md, Marker). Each row is
//! held when its outcome is the rule's:
//!
//! - `exchange`: a frame account 1 writes, signed under its device key over the room's id, crosses
//!   to account 2 as bytes and places there; the wire carries its writes by name.
//! - `forged`: a frame naming account 1's author signed by account 3's key, and account 1's frame
//!   with its body altered after signing, each fault their link and place nothing.
//! - `principal`: a frame's principal record, its writer and counter, is in the header its device
//!   key signs: one whose counter a relayer altered faults its link and places nothing, and the
//!   unaltered one places with the counter its author wrote.
//! - `claimed`: account 1's write over a cell account 2's placed, undecided frame holds claims that
//!   record, kept with the push's frame in its frames record (`z`) until the push settles.
//! - `restart`: account 2's store keeps every frame it holds; reopened, the room holds them again
//!   in the same order, and its own next frame takes the turn past those it wrote before.
//! - `removed`: an ordered `Remove` of account 1's root, as the logs hold it, decides account 1's
//!   undecided frame: the cell it placed shows it no longer.
//! - `deleted`: a membership delete signed by its remover's device key withholds the removed
//!   account at once; one signed by a key that is not the remover's, one naming an account the
//!   logs do not seat, and a second delete of an account already held are never held, so no
//!   member makes an end withhold an account by its word alone and the held deletes stay at most
//!   one an account.
//! - `restored`: the frame account 1's device wrote for a record is held by a device of account 2
//!   that the logs then seat as account 1's own, and a carried push finds it by the record's
//!   principal, as it does for a frame held after the seat (docs/spec/sync/peers.yaml, Carried).
//! - `parked`: a far end's streams naming rooms not yet seated park, holding at most a message's
//!   bound and its length a link, past which the link is refused `limit` (docs/spec/sync/peers.yaml,
//!   Room).
//! - `dial`: account 1's device holds a room with account 2's, a device of another principal its
//!   own directory never lists. Its room asks the deployment for its co-member's home relay
//!   (docs/spec/sync/peers.yaml, Homes); until the answer lands no address reaches account 2 and
//!   nothing is dialed; once the book holds the relay the endpoint shares, the core dials account
//!   2 through it, and the link that comes up carries the room's stream, its id written first.
//! - `leases`: account 2's device presents a lease for each answer of two queries over N answers;
//!   account 1 keeps the latest of each query and arguments alone, so the leases it holds of
//!   account 2 are 2 at N and at 10N (docs/spec/sync/peers.yaml, Projected; principles.Cost).
//! - `once`: account 1's device commits k records over one cell where account 2's m undecided
//!   records stand: the kernel's commit (`Rooms::committed`) claims each foreign cell once, in the
//!   first push over it, and no later commit rewrites an earlier push, so the queued pushes hold m
//!   claims, never k × m; and once
//!   account 2's signed verdicts decide its records, the claimed cells the room holds are none
//!   (docs/spec/sync/peers.yaml, Superseded).
//! - `voided`: account 2 presents a lease the deployment signed that returned `notes/n1` whole,
//!   its `shared` read. A commit of account 1 writing `title` alone crosses as a body; one writing
//!   `shared`, a field the query read, crosses as its header, and the `title` commit after it too,
//!   for the lease is void while that frame is undecided: both judged by the kernel's own filing of
//!   the presented lease (docs/spec/sync/peers.yaml, Projected).
//! - `scoped`: a device's leases of two rooms' answers: its room's stream carries that room's alone.
//! - `replayed`: a lease the deployment signed for another account's caller, presented by account
//!   2, is never filed; account 2's own is.
//! - `declared`: a message or a room's name declaring 2^40 bytes faults its link at its first
//!   bytes, never buffered toward its length (docs/spec/sync/peers.yaml, Bounded). `chunked`
//!   beside it: a message arriving in 4 KiB chunks moves each byte inside its link's buffer at
//!   most twice.
//! - `senders`: N members each add one sender record of the room's audience keyring, each at one
//!   of two linked ends in turn, which answer each other's tips and sender ranges as the core
//!   does; the bytes crossing the link a record are within 2x at 10N of N, so a room's record
//!   traffic is linear in its members, and both ends end holding all N
//!   (docs/spec/sync/peers.yaml, Keyrings; principles.Cost). `reused` beside it: a member's
//!   sender key id reused under a second generation reaches the other end too, so two records
//!   never share a reconciled id.
//! - `anchored`: account 2's frame anchored past the audience log account 1's device holds is held
//!   back by account 2's end; sent regardless, it waits while that log is not read through the
//!   deployment's answer, kept in the store; once it is, the turn refuses the frame, its author
//!   unconvicted, and the store drops it, so a reopen holds no wait (docs/spec/sync/peers.yaml,
//!   Room).
//! - `lagged`: account 2's frame anchored one entry past the log account 1 holds read through
//!   the deployment's answer is held back until account 1's tips show the entry, so it never waits
//!   or is refused there, and shows once the entry lands (docs/spec/sync/peers.yaml, Room).
//! - `convicted`: a conviction by a relayed proof outlives the device's removal from the logs: a
//!   reopen still convicts it and shows none of its forked turn (docs/spec/sync/peers.yaml,
//!   Forked).
//! - `succeeded`: account 2's frame anchored on the audience's first root, past its first entry,
//!   places at a device seated after a succession, which holds that root's log as the keys verified
//!   it (docs/spec/sync/keys.yaml, Succeeded).
//! - `early`: account 2's frame placed at account 1 is decided by the marks of an answer that
//!   arrives before the store holds its row: the marks are kept by the row's name and land when
//!   the row does, so the frame leaves the offline view then and is never counted twice
//!   (docs/spec/sync/peers.yaml, Ranked).
//! - `forked`: account 1's device and a copy a restore resumed at an older turn each write that
//!   turn to different members; once linked, those members compare chain digests at `hello`,
//!   convict the device from that turn, and the proof reaches a member that held one branch alone
//!   and both copies, which write no room frame after it (docs/spec/sync/peers.yaml, Forked).
//!   `chained` beside it: the copy's next turn, relayed to a member holding the other branch over
//!   a link opened before the fork, states a chain that is not the held one, which convicts.
//! - `verdict`: a verdict account 2 holds of a frame its landed marks then let it prune answers
//!   the `Undecided` of account 3, away while it went round, so account 3 never shows the
//!   rejected write; it retires once every seated device holds it (docs/spec/sync/peers.yaml,
//!   Released). `relinked` beside it: an end that takes a frame from a verdict-less end while
//!   linked to the verdict's holder asks that link, and shows the write at no point after.
//! - `cut`: a device convicted after 100 and 1,000 frames: the store keeps its proof and
//!   last header, never a body past the cut (docs/spec/sync/peers.yaml, Forked).
//! - `observed`: the `peers` report's room names the device its deepest unheld reference blames
//!   and the device a fork proof convicts, each by user and key; a convicted device of this
//!   device's own account is handed to its keys to remove (docs/spec/sync/peers.yaml, Observed;
//!   docs/spec/sync/keys.yaml, Leave).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use bench_trace::KEY;
use bench_trace::fixture::inputs::Inputs;
use binding::CoreEffect;
use remote::link::room::{
    Author, Device, Era, Lease, Member, Message, Motion, Named, Out, Principal, Proof, Stream,
};
use remote::link::senders::Senders;
use remote::link::wire::{Records, Tip};
use storage::room::Effect;
use storage::{EmbeddedStore, KeyringSender, StorageError};
use value::Hex;

const NAME: &str = "k57a1room";
const RING: [u8; 32] = [7; 32];

struct All;

impl Lease for All {
    fn covers(&self, _: u32, _: &[Named]) -> bool {
        true
    }

    fn read(&self, _: u32, _: &str, _: &str, _: &str) -> bool {
        false
    }
}

fn seed(account: u8) -> Option<seal::Seed> {
    seal::Seed::take(vec![account; 32])
}

fn key(account: u8) -> [u8; 32] {
    seed(account).map_or([0; 32], |seed| seed.key())
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

const fn root(account: u8) -> [u8; 32] {
    [100 + account; 32]
}

fn members(accounts: u8) -> Vec<Member> {
    (1..=accounts)
        .map(|account| Member {
            root: root(account),
            admitted: [200 + account; 32],
            devices: vec![Device {
                key: key(account),
                author: author(account),
            }],
        })
        .collect()
}

fn end(account: u8, accounts: u8) -> Stream {
    Stream::new(
        NAME,
        RING,
        key(account),
        author(account),
        &[account; 32],
        &members(accounts),
    )
}

fn named(row: &str, field: &str) -> Named {
    Named {
        table: "notes".to_owned(),
        row: row.to_owned(),
        field: field.to_owned(),
        own: false,
        effect: Effect::Reset,
        epoch: None,
        motion: Motion::Stay,
        value: None,
    }
}

fn sign(account: u8) -> impl FnMut(&[u8; 32]) -> [u8; 64] {
    let signer = seed(account);
    move |digest| {
        signer
            .as_ref()
            .map_or([0; 64], |signer| signer.roomed(digest))
    }
}

/// The ends of one room and the links between them: each link's id at each end.
struct World {
    ends: Vec<Stream>,
    far: BTreeMap<(usize, u32), (usize, u32)>,
    next: u32,
    faults: Vec<(usize, u32)>,
}

impl World {
    fn new(accounts: u8) -> Self {
        Self {
            ends: (1..=accounts)
                .map(|account| end(account, accounts))
                .collect(),
            far: BTreeMap::new(),
            next: 1,
            faults: Vec::new(),
        }
    }

    fn link(&mut self, a: usize, b: usize) {
        let account = |at: usize| u8::try_from(at + 1).unwrap_or(0);
        self.join(a, b, &key(account(a)), &key(account(b)));
    }

    /// Links the ends `a` and `b`, whose device keys are `at_a` and `at_b`.
    fn join(&mut self, a: usize, b: usize, key_a: &[u8; 32], key_b: &[u8; 32]) {
        let (at_a, at_b) = (self.next, self.next + 1);
        self.next += 2;
        self.far.insert((a, at_a), (b, at_b));
        self.far.insert((b, at_b), (a, at_a));
        if let Some(end) = self.ends.get_mut(a) {
            end.linked(at_a, key_b);
        }
        if let Some(end) = self.ends.get_mut(b) {
            end.linked(at_b, key_a);
        }
    }

    /// Ends every link between `a` and `b`.
    fn cut(&mut self, a: usize, b: usize) {
        let links: Vec<((usize, u32), (usize, u32))> = self
            .far
            .iter()
            .filter(|((near, _), (far, _))| (*near, *far) == (a, b) || (*near, *far) == (b, a))
            .map(|(near, far)| (*near, *far))
            .collect();
        for ((near, link), _) in links {
            self.far.remove(&(near, link));
            if let Some(end) = self.ends.get_mut(near) {
                end.unlinked(link);
            }
        }
    }

    fn writes(&mut self, at: usize, account: u8, row: &str) {
        if let Some(end) = self.ends.get_mut(at) {
            end.frame(
                &[named(row, "title")],
                Principal::default(),
                &mut sign(account),
                &All,
            );
        }
    }

    fn convicts(&self, at: usize, by: Author) -> bool {
        self.ends
            .get(at)
            .is_some_and(|end| end.room().convicted().any(|author| author == by))
    }

    /// Carries every message any end sends, as bytes, until none sends more.
    fn pump(&mut self) {
        loop {
            let mut moved = false;
            for near in 0..self.ends.len() {
                let Some(at) = self.ends.get_mut(near) else {
                    continue;
                };
                let effects: Vec<Out> = at.effects().collect();
                let mut sends = Vec::new();
                for effect in effects {
                    match effect {
                        Out::Send { link, message } => sends.push((link, at.encode(&message))),
                        Out::Fault { link } => self.faults.push((near, link)),
                        Out::Fence | Out::Dial { .. } | Out::Refuse { .. } | Out::Leased { .. } => {
                        }
                    }
                }
                for (link, bytes) in sends {
                    moved = true;
                    if let Some((far, at)) = self.far.get(&(near, link)).copied()
                        && let Some(end) = self.ends.get_mut(far)
                    {
                        end.bytes(at, &bytes, &All);
                    }
                }
            }
            if !moved {
                return;
            }
        }
    }

    /// Sends `bytes` to `to` as if over its link from `from`.
    fn inject(&mut self, from: usize, to: usize, bytes: &[u8]) {
        let link = self
            .far
            .iter()
            .find(|((near, _), (far, _))| *near == from && *far == to)
            .map(|(_, (_, at))| *at);
        if let (Some(link), Some(end)) = (link, self.ends.get_mut(to)) {
            end.bytes(link, bytes, &All);
        }
    }

    fn holds(&self, at: usize, by: Author) -> u32 {
        self.ends.get(at).map_or(0, |end| {
            end.room()
                .vector()
                .into_iter()
                .find(|(author, _)| *author == by)
                .map_or(0, |(_, turn)| turn)
        })
    }

    fn shows(&self, at: usize, row: &str, field: &str) -> bool {
        self.ends
            .get(at)
            .and_then(|end| end.render("notes", row, field))
            .is_some_and(|rendered| rendered.standing.is_some())
    }
}

/// A copy of account 1's device a restore resumed under its key at an older turn.
fn copy(accounts: u8) -> Stream {
    Stream::new(NAME, RING, key(1), author(1), &[1; 32], &members(accounts))
}

/// docs/spec/sync/peers.yaml, Forked: account 1's device and a copy a restore resumed at turn 1
/// each write turn 1, one reaching account 2 (relaying to account 4), the other account 3. Linked
/// afterwards, accounts 2 and 3 compare their chains at `hello`, find the fork, and convict
/// account 1's device from turn 1; the proof reaches account 4, which never held the other branch,
/// and both copies, which write no room frame after it. Turn 0, below the cut, stays.
fn forked() -> Result<String, String> {
    let mut world = World::new(4);
    world.ends.push(copy(4));
    world.link(0, 1);
    world.link(0, 2);
    world.link(1, 3);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    world.join(4, 2, &key(1), &key(3));
    world.pump();
    world.cut(0, 2);
    world.pump();
    world.writes(0, 1, "n1");
    world.writes(4, 1, "n1'");
    world.pump();
    let before = [1, 2, 3].map(|at| world.convicts(at, author(1)));
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n2");
    world.writes(4, 1, "n2'");
    world.pump();
    let convicted = [1, 2, 3].map(|at| world.convicts(at, author(1)));
    let kept = [1, 2, 3].map(|at| world.shows(at, "n0", "title"));
    let cut = [1, 2, 3].map(|at| world.shows(at, "n1", "title") || world.shows(at, "n1'", "title"));
    let silenced = [1, 2, 3].map(|at| world.holds(at, author(1)));
    let copies = [0, 4].map(|at| {
        world.convicts(at, author(1))
            && world.ends.get_mut(at).is_some_and(|end| {
                end.frame(
                    &[named("n3", "title")],
                    Principal::default(),
                    &mut sign(1),
                    &All,
                )
                .is_none()
            })
    });
    if before.iter().any(|held| *held)
        || !copies.iter().all(|held| *held)
        || !convicted.iter().all(|held| *held)
        || !kept.iter().all(|held| *held)
        || cut.iter().any(|held| *held)
        || silenced.iter().any(|held| *held > 2)
        || !world.faults.is_empty()
    {
        return Err(format!(
            "before the link convicted {before:?}; after: convicted {convicted:?}, turn 0 shown {kept:?}, a turn-1 write shown {cut:?}, account 1 held through {silenced:?}, copies holding the proof and silent {copies:?}, faults {:?}",
            world.faults
        ));
    }
    let proofs: Vec<u64> = world.ends.iter().map(|end| end.counts.proofs).collect();
    Ok(format!(
        "accounts 2, 3 and 4 convict account 1's device from turn 1 (proofs taken by end {proofs:?}); turn 0 stays, both copies write no frame after"
    ))
}

/// docs/spec/sync/peers.yaml, Forked: account 2 holds account 1's turns 0 and 1; a copy a restore
/// resumed at turn 1 writes turns 1 and 2, and turn 2's header reaches account 2 relayed by account
/// 3, over a link opened before the fork. Its chain digest is not the chain account 2 holds
/// through turn 1, which proves the fork: account 2 convicts from turn 1, and so does account 3,
/// which the proof reaches.
fn chained() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    let mut copy = copy(3);
    let Some((header, signature)) = world
        .ends
        .first()
        .and_then(|end| end.room().header(author(1), 0))
        .map(|(header, signature)| (header.clone(), *signature))
    else {
        return Err("account 1 holds no turn 0".to_owned());
    };
    copy.order().take_header(&header, signature);
    world.writes(0, 1, "n1");
    world.pump();
    for row in ["n1'", "n2'"] {
        copy.frame(
            &[named(row, "title")],
            Principal::default(),
            &mut sign(1),
            &All,
        );
    }
    let Some((header, signature)) = copy
        .room()
        .header(author(1), 2)
        .map(|(header, signature)| (header.clone(), *signature))
    else {
        return Err("the copy wrote no turn 2".to_owned());
    };
    let bytes = copy.encode(&Message::Frame {
        header,
        signature,
        writes: None,
    });
    world.inject(2, 1, &bytes);
    world.pump();
    let convicted = [1, 2].map(|at| world.convicts(at, author(1)));
    let kept = [1, 2].map(|at| world.shows(at, "n0", "title"));
    let cut = [1, 2].map(|at| world.shows(at, "n1", "title"));
    if !convicted.iter().all(|held| *held)
        || !kept.iter().all(|held| *held)
        || cut.iter().any(|held| *held)
        || !world.faults.is_empty()
    {
        return Err(format!(
            "convicted {convicted:?}, turn 0 shown {kept:?}, turn 1 shown {cut:?}, faults {:?}",
            world.faults
        ));
    }
    Ok("a relayed turn 2 whose chain is not the held turn 1's convicts account 1's device from turn 1 at accounts 2 and 3".to_owned())
}

/// A header of `by` at `turn` naming `references`, signed by the device key `account`'s seed, its
/// body the room's empty writes.
fn headed(
    by: Author,
    turn: u32,
    body: u8,
    references: Vec<sequence::room::Reference>,
    account: u8,
) -> (sequence::room::Header, [u8; 64]) {
    let mut header = sequence::room::Header {
        author: by,
        turn,
        anchor: 0,
        log: [0; 32],
        era: sequence::room::Era::default(),
        body: if body == 0 {
            remote::link::room::body(NAME, &[])
        } else {
            [body; 32]
        },
        writer: [0; 17],
        counter: 0,
        chain: [0; 32],
        deletes: Vec::new(),
        references,
        digest: [0; 32],
    };
    let mut out = value::Writer::new();
    header.encode(&mut out);
    header.digest = remote::link::room::digest(NAME, &out.finish());
    let signature = sign(account)(&header.digest);
    (header, signature)
}

/// docs/spec/sync/peers.yaml, Observed: account 1's device, beside a second device of its own
/// account, holds a frame of account 2's naming an unheld reference in the capped window, then a
/// fork proof against its sibling: the `peers` report's room names account 2's device as
/// `deepest` and the sibling as `convicted`, each by its user and key, and the sibling is the one
/// device of its own account the turn hands the keys to remove (docs/spec/sync/keys.yaml, Leave).
fn observed(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-observed");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let sibling = Author {
        account: 1,
        device: 2,
    };
    let mut seated = members(2);
    if let Some(first) = seated.first_mut() {
        first.devices.push(Device {
            key: key(3),
            author: sibling,
        });
    }
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        seated,
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    device.user(root(1), "user 1");
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let mut naming = true;
    let mut sent = Vec::new();
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let unheld = sequence::room::Reference {
        author: author(1),
        turn: 0,
        digest: [9; 32],
        era: sequence::room::Era::default(),
        depth: (sequence::room::BOUND >> 1) + 1,
    };
    let (header, signature) = headed(author(2), 0, 0, vec![unheld], 2);
    device.received(
        7,
        4,
        &peer.encode(&Message::Frame {
            header,
            signature,
            writes: Some(Vec::new()),
        }),
    );
    let proof = Proof {
        first: headed(sibling, 4, 1, Vec::new(), 3),
        second: headed(sibling, 4, 2, Vec::new(), 3),
    };
    device.received(
        7,
        4,
        &peer.encode(&Message::Proof {
            proof: Box::new(proof),
        }),
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let rooms = device.rooms();
    let room = rooms.first().ok_or("no room reported")?;
    let blamed = room
        .deepest
        .as_ref()
        .map(|device| (device.user.as_str(), device.device.clone()));
    let convicted: Vec<(&str, String)> = room
        .convicted
        .iter()
        .map(|device| (device.user.as_str(), device.device.clone()))
        .collect();
    let removed = device.convicted();
    if blamed != Some(("user 2", Hex::encode(&key(2))))
        || convicted != [("user 1", Hex::encode(&key(3)))]
        || removed.into_iter().collect::<Vec<_>>() != [key(3)]
    {
        return Err(format!(
            "deepest {blamed:?}, convicted {convicted:?}, handed to the keys {:?}",
            device.convicted().len()
        ));
    }
    Ok("the report names account 2's device deepest and the sibling convicted, by user and key; the sibling is handed to the keys to remove".to_owned())
}

/// docs/spec/sync/peers.yaml, Released, Forked: account 1 writes `n1` (turn 0), every end takes
/// it, then account 3 goes away. Account 1's deployment rejects turn 0 and its verdict reaches
/// account 2; account 1 writes `n1` again (turn 1), applied, whose landed marks decide turns 0 and
/// 1 at accounts 1 and 2, which prune them. Account 3 relinks to both, offline from the
/// deployment: its `Undecided` is answered from the verdict the others keep past the frame, so it
/// never shows the rejected write; once it holds the verdict, account 2 lets it go.
fn verdict(dir: &Path) -> Result<String, String> {
    let mut world = World::new(3);
    let home = dir.join("rooms-verdict");
    std::fs::remove_dir_all(&home).ok();
    let stores: Vec<EmbeddedStore> = (0..2)
        .map(|at| open(&home.join(format!("end{at}"))).map_err(|error| error.to_string()))
        .collect::<Result<_, _>>()?;
    world.link(0, 1);
    world.link(0, 2);
    world.link(1, 2);
    world.pump();
    let titled = |text: &str| Named {
        value: Some(value::Value::String(text.to_owned())),
        ..named("n1", "title")
    };
    if let Some(end) = world.ends.get_mut(0) {
        end.frame(
            &[titled("rejected")],
            Principal::default(),
            &mut sign(1),
            &All,
        );
    }
    world.pump();
    let away_before = world.shows(2, "n1", "title");
    world.cut(2, 0);
    world.cut(2, 1);
    let signer = seed(1).ok_or("no seed")?;
    if let Some(end) = world.ends.get_mut(0) {
        end.rejected(Principal::default(), &mut |statement| {
            signer.said(statement)
        });
    }
    world.pump();
    let applied = Principal {
        writer: [0; 17],
        counter: 2,
    };
    if let Some(end) = world.ends.get_mut(0) {
        end.frame(&[titled("applied")], applied, &mut sign(1), &All);
    }
    world.pump();
    for (at, store) in stores.iter().enumerate() {
        let mut marks = sequence::room::Marks::default();
        marks.take(author(1), 1);
        if let Some(end) = world.ends.get_mut(at) {
            end.land("notes", "n1", "", &[("title".to_owned(), None)], marks);
            end.answered(applied);
            end.persist(store).map_err(|error| error.to_string())?;
        }
    }
    let pruned = world
        .ends
        .get(1)
        .is_some_and(|end| end.room().header(author(1), 0).is_none());
    world.link(2, 0);
    world.link(2, 1);
    world.pump();
    let shown = world
        .ends
        .get(2)
        .and_then(|end| end.render("notes", "n1", "title"))
        .and_then(|rendered| rendered.standing)
        .map(|(by, turn, _)| (by.account, turn));
    let kept = match (world.ends.get_mut(1), stores.get(1)) {
        (Some(end), Some(store)) => {
            end.persist(store).map_err(|error| error.to_string())?;
            end.rejections()
        }
        _ => usize::MAX,
    };
    let said = format!(
        "away end showed turn 0 before {away_before}; account 2 pruned turn 0 {pruned}; relinked, the away end shows {shown:?} (turn 0 is the rejected write); verdicts account 2 keeps once every device holds it: {kept}"
    );
    if !away_before || !pruned || shown == Some((1, 0)) || kept != 0 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Released: account 1's frame reaches accounts 2 and 4; account 1's
/// deployment rejects it and its verdict reaches account 2 alone. Account 3 links to account 2
/// (which holds the verdict and relays no rejected frame), then to account 4 (which holds the frame
/// and no verdict): taking the frame, account 3 asks the link whose far end holds it, and shows
/// the write at no point once the exchange is done; account 4, linked to account 3, learns it too.
fn relinked() -> Result<String, String> {
    let mut world = World::new(4);
    world.link(0, 1);
    world.link(0, 3);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    world.cut(0, 3);
    world.pump();
    let signer = seed(1).ok_or("no seed")?;
    if let Some(end) = world.ends.get_mut(0) {
        end.rejected(Principal::default(), &mut |statement| {
            signer.said(statement)
        });
    }
    world.pump();
    let verdict = world.shows(1, "n0", "title");
    world.link(2, 1);
    world.pump();
    world.link(2, 3);
    world.pump();
    let c = world.shows(2, "n0", "title");
    let d = world.shows(3, "n0", "title");
    let said = format!(
        "account 2 (the verdict) shows {verdict}, account 3 (linked to 2, then 4) shows {c}, account 4 shows {d}, faults {:?}",
        world.faults
    );
    if verdict || c || d || !world.faults.is_empty() {
        return Err(said);
    }
    Ok(said)
}

/// Account 2's store after account 1's device wrote `n` frames there and a copy of it forked turn
/// 0, which convicts it from turn 0: the entries and bytes kept of the room.
fn cut_at(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let home = dir.join(format!("rooms-cut-{n}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    for at in 0..n {
        world.writes(0, 1, &format!("n{at}"));
        world.pump();
    }
    let mut copy = copy(2);
    let forked = copy
        .frame(
            &[named("n0'", "title")],
            Principal::default(),
            &mut sign(1),
            &All,
        )
        .ok_or("the copy wrote no frame")?;
    let end = world.ends.get_mut(1).ok_or("no end")?;
    end.take(None, &forked, &All);
    if !end.room().convicts(author(1)) {
        return Err("the fork convicted nothing".to_owned());
    }
    end.persist(&store).map_err(|error| error.to_string())?;
    let kept = store
        .rooms()
        .read(NAME)
        .map_err(|error| error.to_string())?;
    Ok((kept.len(), kept.iter().map(|(_, entry)| entry.len()).sum()))
}

/// docs/spec/sync/peers.yaml, Forked: a device convicted from turn 0 after writing 100 and 1,000
/// frames: the store keeps its proof and its last header, every body at or past the cut dropped at
/// the conviction, so the entries and bytes kept are within twice at 10x.
fn cut(dir: &Path) -> Result<String, String> {
    let small = cut_at(dir, 100)?;
    let large = cut_at(dir, 1_000)?;
    let said = format!(
        "entries kept {} -> {}, bytes {} -> {} at 100 -> 1000 frames past the cut",
        small.0, large.0, small.1, large.1
    );
    if large.0 > small.0.max(1) * 2 || large.1 > small.1.max(1) * 2 {
        return Err(said);
    }
    Ok(said)
}

fn failed(said: &str) -> StorageError {
    StorageError::Invariant(said.to_owned())
}

fn open(dir: &Path) -> Result<EmbeddedStore, StorageError> {
    std::fs::create_dir_all(dir).map_err(|error| failed(&error.to_string()))?;
    let path = dir.join("store").to_string_lossy().into_owned();
    let inputs = Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        KEY,
        inputs.now,
    )?;
    store.migration().prepare(&storage::StoreSchema {
        hash: "0".repeat(64),
        tables: Vec::new(),
    })?;
    Ok(store)
}

fn exchange() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    if let Some(end) = world.ends.get_mut(0) {
        end.frame(
            &[named("n1", "title")],
            Principal::default(),
            &mut sign(1),
            &All,
        );
    }
    world.pump();
    let held = world.holds(1, author(1));
    if held != 1 || !world.shows(1, "n1", "title") || !world.faults.is_empty() {
        return Err(format!(
            "account 2 holds account 1 through turn {held}, shows the write {}, faults {:?}",
            world.shows(1, "n1", "title"),
            world.faults
        ));
    }
    let bytes = world.ends.get(1).map_or(0, |end| end.counts.bytes_in);
    Ok(format!(
        "account 1's signed frame placed at account 2 from {bytes} B of wire"
    ))
}

fn forged() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(2, 1);
    world.pump();
    // Account 3 signs a frame as account 1's author: its own key, not the one the logs give it.
    let mut liar = end(1, 3);
    let Some(frame) = liar.frame(
        &[named("n1", "title")],
        Principal::default(),
        &mut sign(3),
        &All,
    ) else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let message = Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(frame.writes),
    };
    let bytes = liar.encode(&message);
    world.inject(2, 1, &bytes);
    world.pump();
    let forged_signature = world.ends.get(1).map_or(0, |end| end.counts.forged);
    if forged_signature != 1 || world.holds(1, author(1)) != 0 || world.faults.len() != 1 {
        return Err(format!(
            "a frame signed by another member's key: {forged_signature} forged, account 1 held through {}, {} fault(s)",
            world.holds(1, author(1)),
            world.faults.len()
        ));
    }
    // Account 1's own frame, its body altered after signing.
    let mut honest = end(1, 3);
    let Some(frame) = honest.frame(
        &[named("n2", "title")],
        Principal::default(),
        &mut sign(1),
        &All,
    ) else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let message = Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(frame.writes),
    };
    let mut bytes = honest.encode(&message);
    // The row's name in the body, `n2`, becomes `n3`: the header still names the signed body.
    if let Some(at) = bytes.windows(2).rposition(|pair| pair == b"n2")
        && let Some(byte) = bytes.get_mut(at + 1)
    {
        *byte = b'3';
    }
    world.inject(0, 1, &bytes);
    world.pump();
    let forged_body = world.ends.get(1).map_or(0, |end| end.counts.forged);
    if forged_body != 2 || world.shows(1, "n2", "title") || world.shows(1, "n3", "title") {
        return Err(format!(
            "a body altered after signing: {} forged in all, its write shown {}",
            forged_body,
            world.shows(1, "n2", "title")
        ));
    }
    Ok("a frame signed by another key and a body altered after signing each faulted their link, placing nothing".to_owned())
}

fn restart(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-restart");
    std::fs::remove_dir_all(&home).ok();
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    let store = open(&home).map_err(|error| error.to_string())?;
    let before = {
        let (a, b) = world.ends.split_at_mut(1);
        let (Some(a), Some(b)) = (a.first_mut(), b.first_mut()) else {
            return Err("two ends".to_owned());
        };
        a.frame(
            &[named("n1", "title")],
            Principal::default(),
            &mut sign(1),
            &All,
        );
        b.frame(
            &[named("n2", "title")],
            Principal::default(),
            &mut sign(2),
            &All,
        );
        b.frame(
            &[named("n3", "title")],
            Principal::default(),
            &mut sign(2),
            &All,
        );
        world.pump();
        let Some(b) = world.ends.get_mut(1) else {
            return Err("account 2".to_owned());
        };
        b.persist(&store).map_err(|error| error.to_string())?;
        b.room().vector()
    };
    drop(store);
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut reopened = end(2, 2);
    let taken = reopened
        .restore(&store)
        .map_err(|error| error.to_string())?;
    let after = reopened.room().vector();
    let shown = reopened
        .render("notes", "n1", "title")
        .is_some_and(|shown| shown.standing.is_some());
    let Some(next) = reopened.frame(
        &[named("n4", "title")],
        Principal::default(),
        &mut sign(2),
        &All,
    ) else {
        return Err("the reopened end wrote no frame".to_owned());
    };
    if after != before || next.header.turn != 2 || !shown {
        return Err(format!(
            "reopened: {taken} frame(s) taken again, vector {after:?} against {before:?}, the next own turn {}",
            next.header.turn
        ));
    }
    Ok(format!(
        "{taken} frame(s) kept and taken again in order; the next own frame takes turn 2"
    ))
}

fn removed() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    if let Some(end) = world.ends.get_mut(0) {
        end.frame(
            &[named("n1", "title")],
            Principal::default(),
            &mut sign(1),
            &All,
        );
    }
    world.pump();
    if !world.shows(1, "n1", "title") {
        return Err("account 1's frame never placed".to_owned());
    }
    let ordered = world
        .ends
        .get_mut(1)
        .is_some_and(|end| end.removed_root(&root(1)));
    if !ordered || world.shows(1, "n1", "title") {
        return Err(format!(
            "after the ordered Remove of account 1's root (seated {ordered}) its undecided write still shows"
        ));
    }
    Ok("the ordered Remove decided the removed account's undecided frame".to_owned())
}

fn deleted() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.pump();
    let held = |world: &World| world.ends.get(1).map_or(0, |end| end.removals().len());
    // Account 2 forges a delete of account 3 in account 1's name: signed by its own key.
    let statement = remote::link::room::Deletion::statement(NAME, &root(3), 0, author(1));
    let forged = remote::link::room::Deletion {
        root: root(3),
        at: 0,
        remover: author(1),
        signature: sign(2)(&statement),
    };
    let forged_held = world.ends.get_mut(1).is_some_and(|end| end.delete(&forged));
    // A delete of a root the logs do not seat, signed honestly.
    let statement = remote::link::room::Deletion::statement(NAME, &[9; 32], 0, author(1));
    let stranger = remote::link::room::Deletion {
        root: [9; 32],
        at: 0,
        remover: author(1),
        signature: sign(1)(&statement),
    };
    let stranger_held = world
        .ends
        .get_mut(1)
        .is_some_and(|end| end.delete(&stranger));
    if forged_held || stranger_held || held(&world) != 0 {
        return Err(format!(
            "a delete signed by another key held {forged_held}, one of an unseated root held {stranger_held}, {} held",
            held(&world)
        ));
    }
    // Account 1's own delete of account 3, signed by its key, reaches account 2 as bytes.
    if let Some(end) = world.ends.get_mut(0) {
        end.deleted(&root(3), 0, &mut sign(1));
    }
    world.pump();
    // A second delete of account 3, by account 2, is the same account's: not held again.
    if let Some(end) = world.ends.get_mut(1) {
        end.deleted(&root(3), 0, &mut sign(2));
    }
    world.pump();
    if let Some(end) = world.ends.get_mut(1) {
        end.frame(
            &[named("n5", "title")],
            Principal::default(),
            &mut sign(2),
            &All,
        );
    }
    world.pump();
    let to_removed = world.holds(2, author(2));
    if held(&world) != 1 || to_removed != 0 {
        return Err(format!(
            "after account 1's signed delete: {} delete(s) held at account 2, account 3 holds account 2 through turn {to_removed}",
            held(&world)
        ));
    }
    Ok("only the remover's signed delete of a seated account withheld it; one delete an account held".to_owned())
}

fn dial(dir: &Path) -> Result<String, String> {
    const RELAY: &str = "https://relay.example.test/";
    let home = dir.join("rooms-dial");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    let root = value::Hex::encode(&RING);
    let asked: Vec<(String, Vec<[u8; 32]>)> = device
        .asks()
        .iter()
        .map(|home| (home.root.clone(), home.keys.clone()))
        .collect();
    if asked != [(root.clone(), vec![key(2)])] {
        return Err(format!(
            "the room asks {} home(s), not account 2's alone",
            asked.len()
        ));
    }
    let dials = |effects: &[CoreEffect]| -> Vec<(Vec<u8>, bool)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                CoreEffect::Dial { key, relay, .. } => Some((key.clone(), *relay)),
                _ => None,
            })
            .collect()
    };
    device.reach();
    let before = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    let unsent = device.unsent();
    if !dials(&before).is_empty() || unsent == 0 {
        return Err(format!(
            "with no home known: {} dial(s), {unsent} unsent",
            dials(&before).len()
        ));
    }
    store
        .book()
        .homed(&root, &[(key(2), Some(RELAY.to_owned()))])
        .map_err(|error| error.to_string())?;
    device.rehome(&store).map_err(|error| error.to_string())?;
    let after = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    if dials(&after) != [(key(2).to_vec(), true)] {
        return Err(format!(
            "with account 2's home the endpoint's relay: dials {:?}",
            dials(&after)
        ));
    }
    let again = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    device.linked(7, key(2), true);
    let linked = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    let channels = linked
        .iter()
        .filter(|effect| matches!(effect, CoreEffect::Channel { link: 7 }))
        .count();
    device.streamed(7, Some(4), true);
    let streamed = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    let mut named = value::Writer::new();
    named.str(NAME);
    let named = named.finish();
    let first = streamed.iter().find_map(|effect| match effect {
        CoreEffect::Transmit {
            link: 7,
            channel: 4,
            bytes,
        } => Some(bytes.clone()),
        _ => None,
    });
    if !dials(&again).is_empty() || channels != 1 || first.as_deref() != Some(named.as_slice()) {
        return Err(format!(
            "after the dial: {} dial(s) again, {channels} stream(s) asked on the link, its first bytes {first:?}",
            dials(&again).len()
        ));
    }
    let sent = streamed
        .iter()
        .filter(|effect| matches!(effect, CoreEffect::Transmit { link: 7, .. }))
        .count();
    Ok(format!(
        "no home: 0 dials, {unsent} unsent; the homes answer: 1 dial through the shared relay, none again; the link asked 1 room stream, which named the room first and carried {sent} message(s)"
    ))
}

/// docs/spec/sync/peers.yaml, Superseded: account 1's write over the cell account 2's frame holds
/// placed and undecided claims that record, kept with the push's frame until it settles.
fn claimed(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-claimed");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    let mut peer = end(2, 2);
    let open = kernel::Reach::Open(None);
    device.linked(7, key(2), true);
    device
        .turn(&store, open)
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    peer.linked(9, &key(1));
    let mut naming = true;
    let mut pump = |device: &mut kernel::Rooms, peer: &mut Stream| -> Result<(), String> {
        loop {
            let effects = device
                .turn(&store, open)
                .map_err(|error| error.to_string())?;
            let mut moved = false;
            for effect in effects {
                if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                    // The stream's first bytes name the room to the far end's core, not its stream.
                    if std::mem::take(&mut naming) {
                        continue;
                    }
                    peer.bytes(9, &bytes, &All);
                    moved = true;
                }
            }
            let sends: Vec<Vec<u8>> = peer
                .effects()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|out| match out {
                    Out::Send { link: 9, message } => Some(message),
                    _ => None,
                })
                .map(|message| peer.encode(&message))
                .collect();
            for bytes in sends {
                device.received(7, 4, &bytes);
                moved = true;
            }
            if !moved {
                return Ok(());
            }
        }
    };
    pump(&mut device, &mut peer)?;
    let theirs = Principal {
        writer: [0xcd; 17],
        counter: 9,
    };
    peer.frame(&[named("n1", "title")], theirs, &mut sign(2), &All);
    pump(&mut device, &mut peer)?;
    let (push, written) = record(1, "title", "ours");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(|error| error.to_string())?;
    let pushed = store
        .rooms()
        .pushed("m1")
        .map_err(|error| error.to_string())?;
    let claims: Vec<Claimed> = pushed
        .iter()
        .flat_map(|frame| {
            frame.claims.iter().map(|claim| {
                (
                    frame.room.clone(),
                    claim.writer,
                    claim.counter,
                    claim.cells.clone(),
                )
            })
        })
        .collect();
    let expected = vec![(
        NAME.to_owned(),
        [0xcd; 17],
        9,
        vec![("notes".to_owned(), "n1".to_owned(), "title".to_owned())],
    )];
    if pushed.len() != 1 || claims != expected {
        return Err(format!(
            "{} frame(s) kept for the push, claims {claims:?}",
            pushed.len()
        ));
    }
    Ok("the push's frames record keeps its frame and one claim of account 2's record (counter 9) over notes/n1.title".to_owned())
}

/// A claim as the push's frames record keeps it: its room, the claimed writer and counter, and the
/// cells in plain.
type Claimed = (String, [u8; 17], u64, Vec<(String, String, String)>);

fn early(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-early");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    let mut peer = end(2, 2);
    let open = kernel::Reach::Open(None);
    device.linked(7, key(2), true);
    device
        .turn(&store, open)
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    peer.linked(9, &key(1));
    let mut naming = true;
    let mut pump = |device: &mut kernel::Rooms, peer: &mut Stream| -> Result<(), String> {
        loop {
            let effects = device
                .turn(&store, open)
                .map_err(|error| error.to_string())?;
            let mut moved = false;
            for effect in effects {
                if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                    // The stream's first bytes name the room to the far end's core, not its stream.
                    if std::mem::take(&mut naming) {
                        continue;
                    }
                    peer.bytes(9, &bytes, &All);
                    moved = true;
                }
            }
            let sends: Vec<Vec<u8>> = peer
                .effects()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|out| match out {
                    Out::Send { link: 9, message } => Some(message),
                    _ => None,
                })
                .map(|message| peer.encode(&message))
                .collect();
            for bytes in sends {
                device.received(7, 4, &bytes);
                moved = true;
            }
            if !moved {
                return Ok(());
            }
        }
    };
    pump(&mut device, &mut peer)?;
    peer.frame(
        &[named("n1", "title")],
        Principal::default(),
        &mut sign(2),
        &All,
    );
    pump(&mut device, &mut peer)?;
    let placed = device.shows("notes", "n1", "title");
    let mut marks = sequence::room::Marks::default();
    marks.take(author(2), 0);
    let mut encoded = value::Writer::new();
    marks.encode(&mut encoded);
    let mut units = value::Writer::new();
    units.count(1);
    units.str("notes");
    units.str("n1");
    units.count(1);
    units.str("");
    units.bytes(&encoded.finish());
    units.bytes(&[0]);
    units.count(0);
    device
        .land(&units.finish())
        .map_err(|error| error.to_string())?;
    let before = device.shows("notes", "n1", "title");
    device
        .write("notes", "n1", value::Value::Null)
        .map_err(|error| error.to_string())?;
    let after = device.shows("notes", "n1", "title");
    if !placed || !before || after {
        return Err(format!(
            "account 2's frame placed {placed}; with its marks landed before the row, shown {before}; once the row lands, shown {after}"
        ));
    }
    Ok("the frame placed; its deciding marks, arriving before the row, kept it shown until the row landed, then decided it".to_owned())
}

/// Account 1's device seated under `logs` (oldest root first), read through the deployment's
/// answer where `read`, in a store of its own under `label`; account 2's end, its newest log
/// grown by `ahead` entries past `logs`' last, writes one frame there, carried to the device as a
/// relayer that holds back nothing past the far end's log would send it. Answers how many frames
/// account 2's end held back from the device, as an honest end does.
fn anchored_at(
    dir: &Path,
    label: &str,
    logs: Vec<Vec<([u8; 32], Era)>>,
    read: bool,
    ahead: &[([u8; 32], Era)],
) -> Result<(EmbeddedStore, kernel::Rooms, u64), String> {
    let home = dir.join(format!("rooms-{label}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::logged(
        &store,
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members(2),
        ),
        (&key(1), &[1; 32]),
        logs,
        read,
    )
    .map_err(|error| error.to_string())?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    for (digest, era) in ahead {
        peer.order().extend(*era, *digest);
    }
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    peer.frame(
        &[named("n1", "title")],
        Principal::default(),
        &mut sign(2),
        &All,
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let frame = peer
        .room()
        .frame(author(2), 0)
        .ok_or("account 2 wrote no frame")?;
    let bytes = peer.encode(&Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(frame.writes),
    });
    device.received(7, 4, &bytes);
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    Ok((store, device, peer.counts.ahead))
}

/// docs/spec/sync/peers.yaml, Room: a frame anchored past the log this end holds waits only while
/// that log is short of the deployment's answer; once it is read through, the frame is refused and
/// leaves the store, so no member fills a device's memory or disk one turn at a time.
fn anchored(dir: &Path) -> Result<String, String> {
    let era = Era::default();
    let held = vec![([0; 32], era), ([1; 32], era)];
    let ahead = [([1; 32], era), ([2; 32], era), ([3; 32], era)];
    let kept = |store: &EmbeddedStore| {
        store
            .rooms()
            .read(NAME)
            .map_or(usize::MAX, |kept| kept.len())
    };
    let (unread, waiting, back) = anchored_at(dir, "unread", vec![held.clone()], false, &ahead)?;
    let (unread_waits, unread_kept) = (waiting.waits(), kept(&unread));
    let (read, refusing, _) = anchored_at(dir, "anchored", vec![held.clone()], true, &ahead)?;
    let (read_waits, read_kept) = (refusing.waits(), kept(&read));
    drop(refusing);
    let reopened = kernel::Rooms::logged(
        &read,
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members(2),
        ),
        (&key(1), &[1; 32]),
        vec![held],
        false,
    )
    .map_err(|error| error.to_string())?;
    let said = format!(
        "a frame anchored at 3 past a log of 1, held back {back} time(s) by its writer and sent regardless: log unread {unread_waits} wait(s), {unread_kept} frame(s) kept; log read through {read_waits} wait(s), {read_kept} kept, {} wait(s) after a reopen",
        reopened.waits()
    );
    if back == 0
        || unread_waits != 1
        || unread_kept != 1
        || read_waits != 0
        || read_kept != 0
        || reopened.waits() != 0
    {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/keys.yaml, Succeeded: a device seated after the audience succeeded holds the
/// first root's log as the keys verified it, so a frame anchored on it past its first entry
/// places, as it does at an end that took it before the succession.
fn succeeded(dir: &Path) -> Result<String, String> {
    let first = Era::default();
    let second = Era {
        successions: 1,
        removals: 0,
    };
    let logs = vec![
        vec![([0; 32], first), ([1; 32], first)],
        vec![([0; 32], second)],
    ];
    let (_store, device, _) = anchored_at(dir, "succeeded", logs, true, &[([1; 32], first)])?;
    let shown = device.shows("notes", "n1", "title");
    let said = format!(
        "a frame anchored at 1 on the first root, at a device seated on the second: shown {shown}, {} wait(s)",
        device.waits()
    );
    if !shown || device.waits() != 0 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Room: account 2's audience log is one entry past the log account 1
/// holds read through the deployment's last answer, an `Add` made while account 1 was away.
/// Account 2's frame anchored at that entry is held back from account 1 until account 1's tips
/// show its log reaching it, so it never waits there and no turn's end refuses it: it shows once
/// the entry lands, as does account 2's next frame, and a relink finds account 1's vector past
/// both.
fn lagged(dir: &Path) -> Result<String, String> {
    let era = Era::default();
    let mut world = World::new(2);
    let home = dir.join("rooms-lagged");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    if let Some(device) = world.ends.get_mut(0) {
        device.order().extend(era, [1; 32]);
        device.order().answer(true);
    }
    if let Some(peer) = world.ends.get_mut(1) {
        peer.order().extend(era, [1; 32]);
        peer.order().extend(era, [2; 32]);
    }
    world.link(0, 1);
    world.pump();
    world.writes(1, 2, "n1");
    world.pump();
    let waited = world.ends.first().map_or(0, |end| end.room().waits());
    if let Some(device) = world.ends.get_mut(0) {
        device.persist(&store).map_err(|error| error.to_string())?;
    }
    let after_turn = world.ends.first().map_or(0, |end| end.room().waits());
    if let Some(device) = world.ends.get_mut(0) {
        device.order().extend(era, [2; 32]);
        device.keyrings(&[Tip {
            length: 2,
            tip: [2; 32],
            ..tip(&[])
        }]);
    }
    world.pump();
    let entry = world.shows(0, "n1", "title");
    world.writes(1, 2, "n2");
    world.pump();
    let next = world.shows(0, "n2", "title");
    world.cut(0, 1);
    world.link(0, 1);
    world.pump();
    let relinked = world.shows(0, "n1", "title");
    let held = world.holds(0, author(2));
    let said = format!(
        "a frame anchored one entry past a log read through: {waited} wait(s) before the turn's end, {after_turn} after; once the entry lands it shows {entry}, the next frame {next}; after a relink it shows {relinked}, the vector holding account 2 to {held}"
    );
    if waited != 0 || after_turn != 0 || !entry || !next || !relinked || held != 2 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Forked: account 3 convicts account 1's device of a fork by the proof
/// account 2 relays, never holding the other branch itself. Account 1's log then replaces the
/// device (docs/spec/sync/keys.yaml, Leave), so the logs seat it no more; the conviction outlives
/// that: reopened from its store, account 3 still convicts the device and shows none of its
/// forked turn.
fn convicted(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-convicted");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    let mut copy = copy(3);
    let (header, signature) = world
        .ends
        .first()
        .and_then(|end| end.room().header(author(1), 0))
        .map(|(header, signature)| (header.clone(), *signature))
        .ok_or("account 1 holds no turn 0")?;
    copy.order().take_header(&header, signature);
    world.writes(0, 1, "n1");
    world.pump();
    let before = world.shows(2, "n1", "title");
    copy.frame(
        &[named("n1'", "title")],
        Principal::default(),
        &mut sign(1),
        &All,
    );
    let (header, signature) = copy
        .room()
        .header(author(1), 1)
        .map(|(header, signature)| (header.clone(), *signature))
        .ok_or("the copy wrote no turn 1")?;
    let bytes = copy.encode(&Message::Frame {
        header,
        signature,
        writes: None,
    });
    world.inject(2, 1, &bytes);
    world.pump();
    let proved = world.convicts(2, author(1));
    let mut seated = members(3);
    if let Some(first) = seated.first_mut() {
        first.devices = vec![Device {
            key: key(9),
            author: Author {
                account: 1,
                device: 2,
            },
        }];
    }
    let end = world.ends.get_mut(2).ok_or("no account 3")?;
    end.persist(&store).map_err(|error| error.to_string())?;
    end.seat(author(3), &seated);
    end.persist(&store).map_err(|error| error.to_string())?;
    let memory = (
        end.room().convicts(author(1)),
        end.render("notes", "n1", "title")
            .is_some_and(|rendered| rendered.standing.is_some()),
    );
    drop(store);
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut reopened = Stream::new(NAME, RING, key(3), author(3), &[3; 32], &seated);
    let taken = reopened
        .restore(&store)
        .map_err(|error| error.to_string())?;
    let after = (
        reopened.room().convicts(author(1)),
        reopened
            .render("notes", "n1", "title")
            .is_some_and(|rendered| rendered.standing.is_some()),
    );
    let said = format!(
        "turn 1 shown before the fork {before}; convicted by the relayed proof {proved}; once the logs replace the device (convicts, turn 1 shown) {memory:?}; reopened over {taken} entries {after:?}"
    );
    if !before || !proved || memory != (true, false) || after != (true, false) {
        return Err(said);
    }
    Ok(said)
}

fn principal() -> Result<String, String> {
    let stated = Principal {
        writer: [0xab; 17],
        counter: 7,
    };
    let mut altered = World::new(2);
    altered.link(0, 1);
    altered.pump();
    let mut writer = end(1, 2);
    let Some(frame) = writer.frame(&[named("n1", "title")], stated, &mut sign(1), &All) else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let message = Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(frame.writes),
    };
    let honest = writer.encode(&message);
    let mut bytes = honest.clone();
    let at = bytes
        .windows(17)
        .position(|window| window == [0xab; 17])
        .ok_or("the header states no writer")?;
    if let Some(byte) = bytes.get_mut(at + 17) {
        *byte ^= 1;
    }
    altered.inject(0, 1, &bytes);
    altered.pump();
    let forged = altered.ends.get(1).map_or(0, |end| end.counts.forged);
    if forged != 1 || altered.faults.len() != 1 || altered.holds(1, author(1)) != 0 {
        return Err(format!(
            "a counter altered after signing: {forged} forged, {} fault(s), held through {}",
            altered.faults.len(),
            altered.holds(1, author(1))
        ));
    }
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    world.inject(0, 1, &honest);
    world.pump();
    let counter = world
        .ends
        .get(1)
        .and_then(|end| end.room().header(author(1), 0))
        .map(|(header, _)| (header.writer, header.counter));
    if counter != Some(([0xab; 17], 7)) || !world.faults.is_empty() {
        return Err(format!(
            "the unaltered frame's principal held as {counter:?}, {} fault(s)",
            world.faults.len()
        ));
    }
    Ok(
        "a counter altered after signing faulted its link; the signed one placed with counter 7"
            .to_owned(),
    )
}

fn restored() -> Result<String, String> {
    let stated = Principal {
        writer: [0xab; 17],
        counter: 7,
    };
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    let mut writer = end(1, 2);
    let Some(frame) = writer.frame(&[named("n1", "title")], stated, &mut sign(1), &All) else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let honest = writer.encode(&Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(frame.writes),
    });
    world.inject(0, 1, &honest);
    world.pump();
    let device = Author {
        account: 1,
        device: 2,
    };
    let Some(end) = world.ends.get_mut(1) else {
        return Err("no second end".to_owned());
    };
    let foreign = end.carried(stated).is_some();
    end.seat(device, &members(2));
    let own = end.carried(stated).is_some();
    if foreign || !own {
        return Err(format!(
            "before the seat the record's frame was found as own: {foreign}; after it: {own}"
        ));
    }
    Ok("an account's frame held by another account's device is no record of its own until the logs seat the device as the account's, then it is found by its principal".to_owned())
}

fn parked(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-parked");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    let said = |room: &str, rest: usize| {
        let mut named = value::Writer::new();
        named.str(room);
        let mut bytes = named.finish();
        bytes.resize(bytes.len() + rest, 9);
        bytes
    };
    let turn = |device: &mut kernel::Rooms| {
        device
            .turn(&store, kernel::Reach::Open(None))
            .map_err(|error| error.to_string())
    };
    let refused = |effects: &[CoreEffect]| {
        effects
            .iter()
            .filter(|effect| {
                matches!(effect, CoreEffect::Unlink { refusal: Some(why), .. } if why == "limit")
            })
            .count()
    };
    device.linked(7, key(2), false);
    device.streamed(7, Some(4), false);
    device.received(7, 4, &said("ghost", 1 << 10));
    device.streamed(7, Some(5), false);
    device.received(7, 5, &said("other", 1 << 10));
    let named = device.parked();
    let quiet = refused(&turn(&mut device)?);
    device.streamed(7, Some(6), false);
    device.received(7, 6, &said("ghost", 0));
    device.received(7, 6, &vec![9; remote::link::BOUND]);
    let past = refused(&turn(&mut device)?);
    let after = device.parked();
    if named < 2048 || quiet != 0 || past != 1 || after != 0 {
        return Err(format!(
            "two streams naming rooms not yet seated parked {named} byte(s), {quiet} refusal(s); the link past a message's bound was refused {past} time(s), holding {after} byte(s)"
        ));
    }
    Ok(format!(
        "two streams naming rooms not yet seated parked {named} bytes; the link's streams past a message's bound were refused `limit`, holding 0"
    ))
}

/// A lease of version 4 as `packages/embedded/src/server/lease.ts` writes it, signed whole by the
/// deployment's lease key `deployment`: an answer of `query` to account 2's caller, whose room
/// units digest is `units`, returning the room's row `notes/n1` whole.
fn lease(deployment: &ed25519_dalek::SigningKey, query: &str, units: u64) -> Vec<u8> {
    signed(deployment, query, units, NAME, "user 2")
}

/// A lease of version 4 of the room `room`, answered to the caller `principal`.
fn signed(
    deployment: &ed25519_dalek::SigningKey,
    query: &str,
    units: u64,
    room: &str,
    principal: &str,
) -> Vec<u8> {
    use ed25519_dalek::Signer as _;
    let mut body = value::Writer::new();
    body.byte(4);
    body.raw(&deployment.verifying_key().to_bytes());
    body.str(room);
    body.str(principal);
    let mut digest = [0; 32];
    digest[..8].copy_from_slice(&units.to_le_bytes());
    body.raw(&digest);
    body.str(query);
    body.raw(&[3; 32]);
    body.count(0);
    body.count(0);
    body.count(1);
    body.str("notes");
    body.str("n1");
    body.count(0);
    let mut bytes = body.finish();
    let signature = deployment.sign(&bytes).to_bytes();
    bytes.extend_from_slice(&signature);
    bytes
}

/// The leases account 1 holds of account 2 after `answers` answers, each a new lease of one of two
/// queries, presented over the room's stream as the client presents its pages' leases.
fn leased(dir: &Path, answers: u64) -> Result<usize, String> {
    let home = dir.join(format!("rooms-leases-{answers}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let deployment = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    device.user(root(2), "user 2");
    device.present(&[lease(&deployment, "notes:mine", 0)]);
    let mut peer = end(2, 2);
    let open = kernel::Reach::Open(None);
    device.linked(7, key(2), true);
    device
        .turn(&store, open)
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    peer.linked(9, &key(1));
    let mut naming = true;
    let mut pump = |device: &mut kernel::Rooms, peer: &mut Stream| -> Result<(), String> {
        loop {
            let effects = device
                .turn(&store, open)
                .map_err(|error| error.to_string())?;
            let mut moved = false;
            for effect in effects {
                if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                    if std::mem::take(&mut naming) {
                        continue;
                    }
                    peer.bytes(9, &bytes, &All);
                    moved = true;
                }
            }
            let sends: Vec<Vec<u8>> = peer
                .effects()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|out| match out {
                    Out::Send { link: 9, message } => Some(message),
                    _ => None,
                })
                .map(|message| peer.encode(&message))
                .collect();
            for bytes in sends {
                device.received(7, 4, &bytes);
                moved = true;
            }
            if !moved {
                return Ok(());
            }
        }
    };
    pump(&mut device, &mut peer)?;
    let mut latest = [
        lease(&deployment, "notes:a", 0),
        lease(&deployment, "notes:b", 0),
    ];
    for answer in 1..=answers {
        let at = usize::from(answer % 2 == 1);
        if let Some(slot) = latest.get_mut(at) {
            *slot = lease(
                &deployment,
                if at == 0 { "notes:a" } else { "notes:b" },
                answer,
            );
        }
        peer.present(latest.to_vec());
        pump(&mut device, &mut peer)?;
    }
    Ok(device.leases())
}

/// docs/spec/sync/peers.yaml, Projected; principles.Cost: the leases a device holds of a member
/// over N and 10N answers of two queries.
fn leases(dir: &Path) -> Result<String, String> {
    let (small, big) = (leased(dir, 20)?, leased(dir, 200)?);
    let growth = f64::from(u32::try_from(big).unwrap_or(u32::MAX))
        / f64::from(u32::try_from(small.max(1)).unwrap_or(u32::MAX));
    let said = format!(
        "leases held of account 2 over 20 -> 200 answers of two queries: {small} -> {big} ({growth:.2}x)"
    );
    if small != 2 || big != 2 {
        return Err(said);
    }
    Ok(format!("{said}, the latest of each query and arguments"))
}

/// A lease of version 4 of the room `NAME`, answered to the caller `principal`, returning the
/// room's row `notes/n1` whole with the fields of `read` read.
fn reading(deployment: &ed25519_dalek::SigningKey, principal: &str, read: &[&str]) -> Vec<u8> {
    use ed25519_dalek::Signer as _;
    let mut body = value::Writer::new();
    body.byte(4);
    body.raw(&deployment.verifying_key().to_bytes());
    body.str(NAME);
    body.str(principal);
    body.raw(&[0; 32]);
    body.str("notes:get");
    body.raw(&[3; 32]);
    body.count(0);
    body.count(0);
    body.count(1);
    body.str("notes");
    body.str("n1");
    body.count(read.len());
    for field in read {
        body.str(field);
    }
    let mut bytes = body.finish();
    let signature = deployment.sign(&bytes).to_bytes();
    bytes.extend_from_slice(&signature);
    bytes
}

/// The record `counter` of account 1's device writing `field` of `notes/n1` to `value`, and
/// what its run wrote.
fn record(counter: u64, field: &str, value: &str) -> (storage::push::Push, storage::Writes) {
    let mut image = value::Object::with_capacity(1);
    image.insert(field, value::Value::String(value.to_owned()));
    let push = storage::push::Push {
        mutation_id: format!("m{counter}"),
        logical_fingerprint: String::new(),
        commit_seq: i64::try_from(counter).unwrap_or(i64::MAX),
        runtime: storage::push::Runtime {
            schema_hash: String::new(),
            module_graph_hash: String::new(),
            contract_id: String::new(),
        },
        runtime_at: 0,
        function_name: "f".to_owned(),
        args: value::Value::Null,
        id_paths: Vec::new(),
        mutation_time: 0.0,
        local_schedules: Vec::new(),
        inserts: Vec::new(),
        counter,
        clock: 0,
        minted: 0,
        fields: Vec::new(),
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: vec![storage::push::Image::Value {
            table: "notes".to_owned(),
            row_id: "n1".to_owned(),
            value: value::Value::Object(image),
            collaborative: Vec::new(),
            creation_time: 0.0,
        }],
        unset: Vec::new(),
        revision_checkpoints: Vec::new(),
    };
    let written = storage::Writes {
        images: push.after_images.clone(),
        unset: Vec::new(),
    };
    (push, written)
}

/// docs/spec/sync/peers.yaml, Projected: account 1's commits of `fields` in turn, each over
/// `notes/n1`, against account 2's presented lease that read `shared`: how each crossed to account
/// 2, a body where its write stands there, its header alone otherwise.
fn crossed(dir: &Path, label: &str, fields: &[&str]) -> Result<Vec<String>, String> {
    let (store, mut device, mut peer) = device(dir, label)?;
    let deployment = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    device.present(&[bound(&deployment, "notes:mine", NAME, "user 1")]);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    peer.present(vec![reading(&deployment, "user 2", &["shared"])]);
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    if device.leases() != 1 {
        return Err(format!(
            "{} lease(s) filed of account 2, want 1",
            device.leases()
        ));
    }
    let mut crossed = Vec::new();
    for (at, field) in fields.iter().enumerate() {
        let (push, written) = record(at as u64 + 1, field, "v");
        device
            .committed(&store, (&push, &written), [1; 16])
            .map_err(|error| error.to_string())?;
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        let body = peer
            .render("notes", "n1", field)
            .is_some_and(|rendered| rendered.standing.is_some());
        crossed.push(format!("{field} {}", if body { "body" } else { "header" }));
    }
    Ok(crossed)
}

/// docs/spec/sync/peers.yaml, Projected: see the module's `voided`.
fn voided(dir: &Path) -> Result<String, String> {
    let covered = crossed(dir, "covered", &["title"])?.join(", ");
    let voided = crossed(dir, "voided", &["shared", "title"])?.join(", ");
    let said =
        format!("under the lease alone: {covered}; behind a write of a read field: {voided}");
    if covered != "title body" || voided != "shared header, title header" {
        return Err(format!(
            "{said} (want title body; shared header, title header)"
        ));
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Superseded: see the module's `once`; `(made, first, held, pruned)`:
/// the claims the queued pushes hold, those the first push holds, and the claimed cells the room
/// holds before and after the verdicts.
fn claimed_over(dir: &Path, k: u64, m: u64) -> Result<(usize, usize, usize, usize), String> {
    let (store, mut device, mut peer) = device(dir, &format!("once-{k}-{m}"))?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let theirs = |counter: u64| Principal {
        writer: [0xcd; 17],
        counter,
    };
    for counter in 1..=m {
        let write = Named {
            value: Some(value::Value::String(format!("b{counter}"))),
            ..named("n1", "title")
        };
        peer.frame(&[write], theirs(counter), &mut sign(2), &All);
    }
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    for counter in 1..=k {
        let (push, written) = record(counter, "title", &format!("a{counter}"));
        device
            .committed(&store, (&push, &written), [1; 16])
            .map_err(|error| error.to_string())?;
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    }
    let (mut made, mut first) = (0, 0);
    for counter in 1..=k {
        let pushed = store
            .rooms()
            .pushed(&format!("m{counter}"))
            .map_err(|error| error.to_string())?;
        let claims: usize = pushed.iter().map(|frame| frame.claims.len()).sum();
        made += claims;
        if counter == 1 {
            first = claims;
        }
    }
    let held = device.claimants();
    let signer = seed(2).ok_or("no seed")?;
    for counter in 1..=m {
        peer.rejected(theirs(counter), &mut |statement| signer.said(statement));
    }
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    Ok((made, first, held, device.claimants()))
}

/// docs/spec/sync/peers.yaml, Superseded: see the module's `once`.
fn once(dir: &Path) -> Result<String, String> {
    let mut said = Vec::new();
    let mut failed = false;
    for (k, m) in [(10, 10), (100, 100)] {
        let (made, first, held, pruned) = claimed_over(dir, k, m)?;
        said.push(format!(
            "{k} own over {m} foreign: {made} claims across the queued pushes, {first} in the first, {held} claimed cells held, {pruned} once the foreign records were rejected"
        ));
        let m = usize::try_from(m).unwrap_or(usize::MAX);
        failed |= made != m || first != m || pruned != 0;
    }
    let said = said.join("; ");
    if failed {
        return Err(format!(
            "{said} (want m claims, all in the first push, and 0 held once decided)"
        ));
    }
    Ok(said)
}

/// A lease of `query` signed by `deployment` for the room `room` and the caller `principal`.
fn bound(
    deployment: &ed25519_dalek::SigningKey,
    query: &str,
    room: &str,
    principal: &str,
) -> Vec<u8> {
    signed(deployment, query, 0, room, principal)
}

/// Account 1's device seated in the room `NAME` with account 2, and account 2's end of the room.
fn device(dir: &Path, label: &str) -> Result<(EmbeddedStore, kernel::Rooms, Stream), String> {
    let home = dir.join(format!("rooms-{label}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::open(
        &store,
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    device.user(root(2), "user 2");
    Ok((store, device, end(2, 2)))
}

/// Links the device to account 2's end over link 7 (9 at the far end), stream 4.
fn joined(
    store: &EmbeddedStore,
    device: &mut kernel::Rooms,
    peer: &mut Stream,
) -> Result<(), String> {
    device.linked(7, key(2), true);
    device
        .turn(store, kernel::Reach::Open(None))
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    peer.linked(9, &key(1));
    Ok(())
}

/// Carries every message between the device and account 2's end until neither sends more,
/// appending what the device transmits on its room stream past the room's name to `sent`.
fn carry(
    store: &EmbeddedStore,
    device: &mut kernel::Rooms,
    peer: &mut Stream,
    naming: &mut bool,
    sent: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        let effects = device
            .turn(store, kernel::Reach::Open(None))
            .map_err(|error| error.to_string())?;
        let mut moved = false;
        for effect in effects {
            if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                if std::mem::take(naming) {
                    continue;
                }
                sent.extend_from_slice(&bytes);
                peer.bytes(9, &bytes, &All);
                moved = true;
            }
        }
        let sends: Vec<Vec<u8>> = peer
            .effects()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|out| match out {
                Out::Send { link: 9, message } => Some(message),
                _ => None,
            })
            .map(|message| peer.encode(&message))
            .collect();
        for bytes in sends {
            device.received(7, 4, &bytes);
            moved = true;
        }
        if !moved {
            return Ok(());
        }
    }
}

/// How many times `lease`'s signature appears in `bytes`.
fn seen(bytes: &[u8], lease: &[u8]) -> usize {
    let signature = lease
        .get(lease.len().saturating_sub(64)..)
        .unwrap_or_default();
    bytes.windows(64).filter(|at| *at == signature).count()
}

/// docs/spec/sync/peers.yaml, Projected: the device presents its leases of two rooms' answers, and
/// its room's stream carries only that room's: a lease of another room never reaches this room's
/// members.
fn scoped(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "scoped")?;
    let deployment = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    let own = bound(&deployment, "notes:mine", NAME, "user 1");
    let other = bound(&deployment, "notes:theirs", "k57a1other", "user 1");
    device.present(&[own.clone(), other.clone()]);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let (mine, theirs) = (seen(&sent, &own), seen(&sent, &other));
    let said = format!(
        "the room's stream carried its own room's lease {mine} time(s) and another room's {theirs} ({} B of leases on it)",
        own.len() * mine + other.len() * theirs
    );
    if mine != 1 || theirs != 0 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Projected: account 2 presents a lease the deployment signed for
/// account 3's caller, then one of its own: the device files its own alone, so no member replays
/// another's lease to read what that member's answers disclose.
fn replayed(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "replayed")?;
    let deployment = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    device.present(&[bound(&deployment, "notes:mine", NAME, "user 1")]);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    peer.present(vec![bound(&deployment, "notes:admin", NAME, "user 3")]);
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let replayed = device.leases();
    peer.present(vec![bound(&deployment, "notes:own", NAME, "user 2")]);
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let own = device.leases();
    let said = format!(
        "account 2 presenting account 3's lease: {replayed} filed; its own: {own} filed (0, 1 is the law)"
    );
    if replayed != 0 || own != 1 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Bounded: a message declaring 2^40 bytes, followed by 64 KiB of them,
/// faults the room stream's link at once, and the first bytes of a stream the far end opened
/// declaring a room id of 2^40 bytes refuse its link `limit` at once: neither buffers toward the
/// length a peer declares.
fn declared(dir: &Path) -> Result<String, String> {
    let mut head = value::Writer::new();
    head.u64(1 << 40);
    let mut bytes = head.finish();
    bytes.resize(bytes.len() + (64 << 10), 9);
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    world.inject(1, 0, &bytes);
    world.pump();
    let faulted = world.faults.len();
    let (store, mut device, _) = device(dir, "declared")?;
    device.linked(7, key(2), false);
    device.streamed(7, Some(4), false);
    device.received(7, 4, &bytes);
    let refused = device
        .turn(&store, kernel::Reach::Open(None))
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|effect| {
            matches!(effect, CoreEffect::Unlink { refusal: Some(why), .. } if why == "limit")
        })
        .count();
    let said = format!(
        "2^40 bytes declared, 64 KiB sent: the room stream's link faulted {faulted} time(s); a stream naming a room that long refused `limit` {refused} time(s) (1, 1 is the law)"
    );
    if faulted != 1 || refused != 1 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/principles.yaml, Cost: a message of `length` bytes arriving at a room stream in 4 KiB
/// chunks: the bytes its link's buffer moved, a message byte.
fn chunks(length: usize) -> f64 {
    let mut head = value::Writer::new();
    head.count(length);
    let mut bytes = head.finish();
    bytes.resize(bytes.len() + length, 9);
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    for chunk in bytes.chunks(4 << 10) {
        world.inject(1, 0, chunk);
    }
    let copied = world.ends.first().map_or(0, |end| end.counts.copied);
    u32::try_from(copied).map_or(f64::MAX, f64::from)
        / f64::from(u32::try_from(length).unwrap_or(u32::MAX))
}

/// docs/spec/principles.yaml, Cost: a 1 MiB and an 8 MiB message arriving in 4 KiB chunks move
/// each byte inside the link's buffer at most twice, never the whole remainder a chunk.
fn chunked() -> Result<String, String> {
    let (small, big) = (chunks(1 << 20), chunks(8 << 20));
    let said = format!(
        "1 MiB in 4 KiB chunks moved {small:.3} B a message byte, 8 MiB {big:.3} (within 2 is the law)"
    );
    if small > 2.0 || big > 2.0 {
        return Err(said);
    }
    Ok(said)
}

/// The sender id member `member` draws: `SplitMix64` of its number, spread as drawn keys' ids are.
fn drawn(member: u64) -> [u8; 16] {
    let mix = |seed: u64| {
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut id = [0; 16];
    id[..8].copy_from_slice(&mix(member * 2).to_le_bytes());
    id[8..].copy_from_slice(&mix(member * 2 + 1).to_le_bytes());
    id
}

/// Member `member`'s sender record of the audience keyring under the generation `key`: 176 bytes,
/// a sender key's (its 80-byte wrap, signer and signature), which name the generation and the
/// sender key's id.
fn sender_under(member: u64, key: [u8; 16]) -> KeyringSender {
    let id = drawn(member);
    let mut bytes = vec![0; 176];
    bytes[..16].copy_from_slice(&key);
    bytes[16..32].copy_from_slice(&id);
    KeyringSender {
        root: RING,
        key,
        sender: Hex::encode(&id),
        bytes,
    }
}

fn sender(member: u64) -> KeyringSender {
    sender_under(member, [9; 16])
}

/// What an end holding `held` tells of the audience keyring; both ends hold one log.
fn tip(held: &[KeyringSender]) -> Tip {
    Tip {
        root: RING,
        length: 1,
        tip: [1; 32],
        senders: Senders::new(held, &RING).whole(),
    }
}

/// One keyring turn at every end, as `kernel::Rooms::keyrings` takes it: the records links
/// brought kept, the end's tips told where they moved, then each link's tips and sender ranges
/// answered with what the far end lacks, the records and ranges answered counted in `sent`.
/// Whether any end had anything to take or answer.
fn keyed(world: &mut World, held: &mut [Vec<KeyringSender>], sent: &mut [u64; 2]) -> bool {
    let mut any = false;
    for (end, held) in world.ends.iter_mut().zip(held.iter_mut()) {
        let (told, brought) = end.asked();
        any |= !told.is_empty() || !brought.is_empty();
        let mut asks = Vec::new();
        let before = held.len();
        for (link, records) in brought {
            if !records.ranges.is_empty() {
                asks.push((link, records.ranges));
            }
            for record in records.senders {
                if held
                    .iter()
                    .all(|kept| (kept.key, &kept.sender) != (record.key, &record.sender))
                {
                    held.push(record);
                }
            }
        }
        if held.len() != before {
            end.keyrings(&[tip(held)]);
        }
        let answers = told
            .into_iter()
            .flat_map(|(link, tips, _)| tips.into_iter().map(move |tip| (link, vec![tip.senders])))
            .chain(asks);
        for (link, far) in answers {
            let (senders, ranges) = Senders::new(held, &RING).answer(&far);
            sent[0] += senders.len() as u64;
            sent[1] += ranges.len() as u64;
            end.keys(
                link,
                vec![Records {
                    root: RING,
                    from: 0,
                    entries: Vec::new(),
                    wrap: None,
                    senders,
                    ranges,
                }],
            );
        }
    }
    any
}

/// The bytes crossing the link while `members` members each add one sender record, at the two
/// ends in turn, each settled before the next, the records and ranges sent among them, and the
/// records each end holds after.
fn reconciled(members: u64) -> (u64, u64, [u64; 2], [usize; 2]) {
    let mut world = World::new(2);
    world.link(0, 1);
    let mut held = vec![Vec::new(), Vec::new()];
    let mut answered = [0; 2];
    let settle = |world: &mut World, held: &mut [Vec<KeyringSender>], sent: &mut [u64; 2]| {
        loop {
            world.pump();
            if !keyed(world, held, sent) {
                return;
            }
        }
    };
    settle(&mut world, &mut held, &mut answered);
    let sent = |world: &World| {
        world.ends.iter().fold((0, 0), |(all, keys), end| {
            (all + end.counts.bytes_out, keys + end.counts.key_bytes)
        })
    };
    let before = sent(&world);
    for member in 0..members {
        let at = usize::from(member % 2 == 1);
        if let (Some(end), Some(held)) = (world.ends.get_mut(at), held.get_mut(at)) {
            held.push(sender(member));
            end.keyrings(&[tip(held)]);
        }
        settle(&mut world, &mut held, &mut answered);
    }
    let after = sent(&world);
    (
        after.0 - before.0,
        after.1 - before.1,
        answered,
        [
            held.first().map_or(0, Vec::len),
            held.get(1).map_or(0, Vec::len),
        ],
    )
}

/// docs/spec/sync/peers.yaml, Keyrings; principles.Cost: the bytes a member's sender record costs
/// the link at N and 10N members.
fn senders() -> Result<String, String> {
    let (small, big) = (10, 100);
    let (small_bytes, small_keys, small_sent, small_held) = reconciled(small);
    let (big_bytes, big_keys, big_sent, big_held) = reconciled(big);
    let wide = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
    let per = |bytes: u64, members: u64| wide(bytes) / wide(members);
    let growth = per(big_bytes, big) / per(small_bytes, small);
    let said = format!(
        "bytes crossing the link a member's sender record over {small} -> {big} members: {:.0} -> {:.0} ({growth:.2}x; key records messages {small_keys} -> {big_keys} B, all messages {small_bytes} -> {big_bytes} B; records sent {} -> {}, sender ranges sent {} -> {}), each end holding {small_held:?} -> {big_held:?}",
        per(small_bytes, small),
        per(big_bytes, big),
        small_sent[0],
        big_sent[0],
        small_sent[1],
        big_sent[1],
    );
    let whole = |held: [usize; 2], members: u64| held.iter().all(|held| *held as u64 == members);
    if growth > 2.0 || !whole(small_held, small) || !whole(big_held, big) {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Keyrings: a member that reuses its sender key's id under a second
/// generation, both ends holding its first record, adds the second at one end; both ends end
/// holding both, so the other end opens the member's values under either generation.
fn reused() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    let first = sender_under(1, [9; 16]);
    let mut held = vec![vec![first.clone()], vec![first]];
    for (end, held) in world.ends.iter_mut().zip(&held) {
        end.keyrings(&[tip(held)]);
    }
    let mut sent = [0; 2];
    let settle = |world: &mut World, held: &mut [Vec<KeyringSender>], sent: &mut [u64; 2]| {
        loop {
            world.pump();
            if !keyed(world, held, sent) {
                return;
            }
        }
    };
    settle(&mut world, &mut held, &mut sent);
    if let (Some(end), Some(at)) = (world.ends.first_mut(), held.first_mut()) {
        at.push(sender_under(1, [10; 16]));
        end.keyrings(&[tip(at)]);
    }
    settle(&mut world, &mut held, &mut sent);
    let counts: Vec<usize> = held.iter().map(Vec::len).collect();
    let said = format!(
        "one sender key id under two generations: each end holds {counts:?} record(s), {} record(s) and {} sender range(s) sent",
        sent[0], sent[1]
    );
    if counts != [2, 2] {
        return Err(said);
    }
    Ok(said)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness").join("rooms"),
        std::path::PathBuf::from,
    );
    let rows: Vec<(&str, Result<String, String>)> = match args.first().map(String::as_str) {
        Some("exchange") => vec![("exchange", exchange())],
        Some("forged") => vec![("forged", forged())],
        Some("principal") => vec![("principal", principal())],
        Some("restart") => vec![("restart", restart(&dir))],
        Some("removed") => vec![("removed", removed())],
        Some("deleted") => vec![("deleted", deleted())],
        Some("dial") => vec![("dial", dial(&dir))],
        Some("early") => vec![("early", early(&dir))],
        Some("anchored") => vec![("anchored", anchored(&dir)), ("succeeded", succeeded(&dir))],
        Some("parked") => vec![("parked", parked(&dir))],
        Some("restored") => vec![("restored", restored())],
        Some("claimed") => vec![("claimed", claimed(&dir))],
        Some("leases") => vec![("leases", leases(&dir))],
        Some("scoped") => vec![("scoped", scoped(&dir))],
        Some("replayed") => vec![("replayed", replayed(&dir))],
        Some("voided") => vec![("voided", voided(&dir))],
        Some("once") => vec![("once", once(&dir))],
        Some("declared") => vec![("declared", declared(&dir)), ("chunked", chunked())],
        Some("senders") => vec![("senders", senders()), ("reused", reused())],
        Some("forked") => vec![("forked", forked()), ("chained", chained())],
        Some("observed") => vec![("observed", observed(&dir))],
        Some("lagged") => vec![("lagged", lagged(&dir))],
        Some("convicted") => vec![("convicted", convicted(&dir))],
        Some("verdict") => vec![("verdict", verdict(&dir)), ("relinked", relinked())],
        Some("cut") => vec![("cut", cut(&dir))],
        Some("all") => vec![
            ("exchange", exchange()),
            ("forged", forged()),
            ("principal", principal()),
            ("restart", restart(&dir)),
            ("removed", removed()),
            ("deleted", deleted()),
            ("dial", dial(&dir)),
            ("early", early(&dir)),
            ("anchored", anchored(&dir)),
            ("succeeded", succeeded(&dir)),
            ("parked", parked(&dir)),
            ("restored", restored()),
            ("claimed", claimed(&dir)),
            ("leases", leases(&dir)),
            ("scoped", scoped(&dir)),
            ("replayed", replayed(&dir)),
            ("voided", voided(&dir)),
            ("once", once(&dir)),
            ("declared", declared(&dir)),
            ("chunked", chunked()),
            ("senders", senders()),
            ("reused", reused()),
            ("forked", forked()),
            ("chained", chained()),
            ("observed", observed(&dir)),
            ("lagged", lagged(&dir)),
            ("convicted", convicted(&dir)),
            ("verdict", verdict(&dir)),
            ("relinked", relinked()),
            ("cut", cut(&dir)),
        ],
        _ => {
            eprintln!(
                "usage: bench-peer rooms exchange | forged | principal | restart [dir] | removed | deleted | dial [dir] | early [dir] | anchored [dir] | parked [dir] | restored | claimed [dir] | leases [dir] | scoped [dir] | replayed [dir] | voided [dir] | once [dir] | declared [dir] | senders | forked | observed [dir] | lagged [dir] | convicted [dir] | verdict [dir] | cut [dir] | all [dir]"
            );
            return ExitCode::FAILURE;
        }
    };
    let mut green = true;
    for (name, outcome) in rows {
        match outcome {
            Ok(said) => println!("rooms {name}: held, {said}"),
            Err(why) => {
                println!("rooms {name}: RED {why}");
                green = false;
            }
        }
    }
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
