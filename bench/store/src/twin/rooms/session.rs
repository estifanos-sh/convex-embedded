//! Room streams between ends over in-process links (docs/spec/sync/peers.yaml, Room, Projected,
//! Fingers): the device's own room stream (`remote::link::room`) at every end, its messages
//! delivered in order on each link. `twin rooms session`. Seeds:
//!
//! - **withheld**: an end holding a member's membership delete sends that member no frame, and a
//!   relayer it streamed the delete to sends it none either, named before namer;
//! - **around**: a relayer that withholds every frame is passed by the witness's steps, the
//!   taker dialing the author's account within as many session events as the room has accounts;
//! - **refused**: a frame its author's `rejected` decided never renders again where an end that
//!   had not heard of the verdict streams it back, and is relayed to no one;
//! - **leased**: a body crosses only within the far member's lease, its header alone outside it;
//! - **projected**: a record's frame holds its writes to the room's rows alone, nothing of another
//!   table or room;
//! - **silenced**: heads queued for a member behind an unacknowledged message are dropped when a
//!   delete removes it, not sent on its acknowledgement;
//! - **relayed**: a frame anchored past the log an end holds is placed by none and relayed to no
//!   one at once, as a chain relays none;
//! - **reseated**: a device the logs seat as a new author writes from turn 0 under it, its first
//!   frame naming its last as `prev`;
//! - **logged**: a verified audience log holds the digest of every entry, which its members'
//!   room frames anchor at.

use std::collections::{BTreeMap, VecDeque};

use remote::link::room::{Author, Cells, Device, Lease, Member, Message, Named, Out, Stream};
use seal::layout::{Anchor, Entry, Kind, Name, Op};
use seal::{Device as Signer, Held, Log, Recipient};
use sequence::room::Era;
use storage::push::{FieldRow, Image, Push, Runtime};
use storage::room::{Effect, Write};
use value::{Digest, Object, Value};

const ROOM: [u8; 32] = [7; 32];
const NAME: &str = "s1";

struct All;

impl Lease for All {
    fn covers(&self, _: u32, _: &[Named]) -> bool {
        true
    }
}

/// A lease naming one account alone.
struct Only(u32);

impl Lease for Only {
    fn covers(&self, account: u32, _: &[Named]) -> bool {
        account == self.0
    }
}

/// The device key of `account`'s one device, whose seed signs its deletes.
fn key(account: u8) -> [u8; 32] {
    seal::Seed::take(vec![account; 32]).map_or([account; 32], |seed| seed.key())
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

fn members(accounts: u8) -> Vec<Member> {
    (1..=accounts)
        .map(|account| Member {
            root: [100 + account; 32],
            admitted: [200 + account; 32],
            devices: vec![Device {
                key: key(account),
                author: author(account),
            }],
        })
        .collect()
}

/// The ends, each a device of its own account, and the links between them: each link's id at
/// each end and the messages in flight on it, by its sending end.
struct World {
    ends: Vec<Stream>,
    links: BTreeMap<(usize, u32), (usize, u32)>,
    flight: VecDeque<(usize, u32, Message)>,
    next: u32,
    /// The ends whose sends of frames and heads are dropped: withholding relayers.
    mute: Vec<usize>,
    /// Every frame message each end received, by its author.
    got: Vec<Vec<(Author, bool)>>,
    /// Every heads message each end received.
    heard: Vec<usize>,
    dials: Vec<Vec<[u8; 32]>>,
}

impl World {
    fn new(accounts: u8) -> Self {
        let members = members(accounts);
        let ends: Vec<Stream> = (1..=accounts)
            .map(|account| {
                Stream::new(
                    NAME,
                    ROOM,
                    key(account),
                    author(account),
                    &[account; 32],
                    &members,
                )
            })
            .collect();
        let count = ends.len();
        Self {
            ends,
            links: BTreeMap::new(),
            flight: VecDeque::new(),
            next: 1,
            mute: Vec::new(),
            got: vec![Vec::new(); count],
            heard: vec![0; count],
            dials: vec![Vec::new(); count],
        }
    }

    fn link(&mut self, a: usize, b: usize) {
        let (at_a, at_b) = (self.next, self.next + 1);
        self.next += 2;
        self.links.insert((a, at_a), (b, at_b));
        self.links.insert((b, at_b), (a, at_a));
        let (key_a, key_b) = (
            key(u8::try_from(a + 1).unwrap_or(0)),
            key(u8::try_from(b + 1).unwrap_or(0)),
        );
        if let Some(end) = self.ends.get_mut(a) {
            end.linked(at_a, &key_b);
        }
        if let Some(end) = self.ends.get_mut(b) {
            end.linked(at_b, &key_a);
        }
    }

    fn collect(&mut self, from: usize) {
        let Some(end) = self.ends.get_mut(from) else {
            return;
        };
        let out: Vec<Out> = end.effects().collect();
        for effect in out {
            match effect {
                Out::Send { link, message } => {
                    let held = matches!(*message, Message::Frame { .. } | Message::Heads { .. });
                    if !(held && self.mute.contains(&from)) {
                        self.flight.push_back((from, link, *message));
                    }
                }
                Out::Dial { key } => {
                    if let Some(dials) = self.dials.get_mut(from) {
                        dials.push(key);
                    }
                }
                Out::Fence | Out::Refuse { .. } | Out::Fault { .. } | Out::Leased { .. } => {}
            }
        }
    }

    fn pump(&mut self, lease: &dyn Lease) {
        for end in 0..self.ends.len() {
            self.collect(end);
        }
        while self.step(lease) {}
    }

    /// The oldest message in flight delivered; whether there was one.
    fn step(&mut self, lease: &dyn Lease) -> bool {
        let Some((from, link, message)) = self.flight.pop_front() else {
            return false;
        };
        let Some((to, at)) = self.links.get(&(from, link)).copied() else {
            return true;
        };
        if let Message::Frame { header, writes, .. } = &message
            && let Some(got) = self.got.get_mut(to)
        {
            got.push((header.author, writes.is_some()));
        }
        if matches!(message, Message::Heads { .. })
            && let Some(heard) = self.heard.get_mut(to)
        {
            *heard += 1;
        }
        if let Some(end) = self.ends.get_mut(to) {
            end.received(at, message, lease);
        }
        self.collect(to);
        true
    }

    fn write(&mut self, end: usize, cell: u32, lease: &dyn Lease) {
        self.compose(end, cell, lease);
        self.pump(lease);
    }

    /// `end`'s own write, its messages collected and none delivered.
    fn compose(&mut self, end: usize, cell: u32, lease: &dyn Lease) {
        if let Some(stream) = self.ends.get_mut(end) {
            let turn = u8::try_from(stream.room().vector().len()).unwrap_or(0);
            stream.write(
                vec![Write {
                    unit: cell,
                    cell,
                    effect: Effect::Reset,
                }],
                [u8::try_from(cell).unwrap_or(0); 32],
                &mut |header| {
                    let mut digest = [0; 32];
                    digest[0] = u8::try_from(header.author.account).unwrap_or(0);
                    digest[1] = u8::try_from(header.turn).unwrap_or(0);
                    digest[2] = turn;
                    digest[3] = 0xaa;
                    (digest, [0; 64])
                },
                lease,
            );
        }
        self.collect(end);
    }

    fn got(&self, end: usize, by: Author) -> usize {
        self.got.get(end).map_or(0, |got| {
            got.iter().filter(|(author, _)| *author == by).count()
        })
    }
}

fn withheld() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.link(0, 2);
    world.pump(&All);
    if let Some(end) = world.ends.get_mut(0) {
        let signer = seal::Seed::take(vec![1; 32]);
        end.deleted(&[103; 32], 0, &mut |digest| {
            signer
                .as_ref()
                .map_or([0; 64], |signer| signer.roomed(digest))
        });
    }
    world.pump(&All);
    world.write(0, 1, &All);
    world.write(0, 2, &All);
    let (to_b, to_c) = (world.got(1, author(1)), world.got(2, author(1)));
    if to_b == 0 {
        return Err("the writer's co-member received none of its frames".to_owned());
    }
    if to_c > 0 {
        return Err(format!(
            "the removed member received {to_c} frame(s) written after the delete reached the writer"
        ));
    }
    Ok(format!(
        "{to_b} frame message(s) to the member, 0 to the removed one"
    ))
}

fn around() -> Result<String, String> {
    let mut world = World::new(4);
    world.mute.push(1);
    world.link(0, 1);
    world.link(1, 2);
    world.link(1, 3);
    world.pump(&All);
    world.write(0, 1, &All);
    if world.got(2, author(1)) > 0 {
        return Err("the withholding relayer forwarded a frame".to_owned());
    }
    let mut events = 0;
    while world
        .ends
        .get(2)
        .is_none_or(|end| end.room().vector().iter().all(|(by, _)| *by != author(1)))
    {
        if events >= 4 {
            return Err(format!(
                "the taker holds no frame of the author after {events} session events"
            ));
        }
        events += 1;
        if let Some(end) = world.ends.get_mut(2) {
            end.event();
        }
        world.collect(2);
        let dials = world.dials.get_mut(2).map_or_default(std::mem::take);
        for dialed in dials {
            if let Some(far) = (1..=4u8).position(|account| key(account) == dialed) {
                world.link(2, far);
            }
        }
        world.pump(&All);
    }
    Ok(format!(
        "the author's frame reached the taker past the withholder in {events} session event(s)"
    ))
}

fn refused() -> Result<String, String> {
    let mut world = World::new(4);
    world.link(0, 1);
    world.link(0, 2);
    world.pump(&All);
    world.write(0, 5, &All);
    let turn = 0;
    if let Some(end) = world.ends.get_mut(1) {
        end.order().reject(author(1), turn);
    }
    world.link(2, 1);
    world.pump(&All);
    let shown = world.ends.get(1).map(|end| end.room().render(5).standing);
    if let Some(Some(standing)) = shown {
        return Err(format!(
            "the refused write renders again as {standing:?} once a peer streams it back"
        ));
    }
    world.link(1, 3);
    world.pump(&All);
    let relayed = world.got(3, author(1));
    if relayed > 0 {
        return Err(format!(
            "the end holding the refusal relayed the refused frame {relayed} time(s)"
        ));
    }
    Ok("the refused write stays out at its holder and is relayed to no one".to_owned())
}

fn leased() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(0, 2);
    world.pump(&Only(2));
    world.write(0, 1, &Only(2));
    let bodies = |end: usize| {
        world.got.get(end).map_or((0, 0), |got| {
            let bodies = got.iter().filter(|(_, body)| *body).count();
            (bodies, got.len() - bodies)
        })
    };
    let ((b_bodies, b_headers), (c_bodies, c_headers)) = (bodies(1), bodies(2));
    if b_bodies != 1 || c_bodies != 0 || c_headers != 1 {
        return Err(format!(
            "leased member got {b_bodies} bodies and {b_headers} headers, unleased {c_bodies} bodies and {c_headers} headers"
        ));
    }
    let placed = world
        .ends
        .get(2)
        .is_some_and(|end| end.room().render(1).standing.is_some());
    if placed {
        return Err("a header alone placed a write".to_owned());
    }
    Ok("the body crossed within the lease, the header alone outside it".to_owned())
}

fn silenced() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(0, 2);
    world.pump(&All);
    world.compose(1, 1, &All);
    world.compose(1, 2, &All);
    world.step(&All);
    world.step(&All);
    if let Some(end) = world.ends.get_mut(0) {
        let signer = seal::Seed::take(vec![1; 32]);
        end.deleted(&[103; 32], 0, &mut |digest| {
            signer
                .as_ref()
                .map_or([0; 64], |signer| signer.roomed(digest))
        });
    }
    world.collect(0);
    world.pump(&All);
    let heard = world.heard.get(2).copied().unwrap_or(0);
    if heard > 1 {
        return Err(format!(
            "the removed member heard {heard} heads messages, {} after the delete reached the relayer",
            heard - 1
        ));
    }
    Ok(
        "the head queued behind the unacknowledged message never reached the removed member"
            .to_owned(),
    )
}

fn relayed() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.pump(&All);
    let Some(link) = world
        .links
        .iter()
        .find_map(|((end, link), (far, _))| (*end == 2 && *far == 1).then_some(*link))
    else {
        return Err("the taker holds no link to the relayer".to_owned());
    };
    world.flight.push_back((
        2,
        link,
        Message::Take {
            author: author(1),
            from: 0,
        },
    ));
    world.pump(&All);
    if let Some(end) = world.ends.get_mut(0) {
        end.order().extend(Era::default(), [1; 32]);
    }
    world.write(0, 1, &All);
    let waits = world.ends.get(1).map_or(0, |end| end.room().waits());
    if waits != 1 {
        return Err(format!("the relayer holds {waits} waiting frame(s), not 1"));
    }
    let relayed = world.got(2, author(1));
    if relayed > 0 {
        return Err(format!(
            "the relayer sent {relayed} frame(s) anchored past the log it holds"
        ));
    }
    Ok("a frame anchored past the held log waits at the relayer and crosses to no one".to_owned())
}

fn reseated() -> Result<String, String> {
    let members = members(2);
    let mut stream = Stream::new(NAME, ROOM, key(1), author(1), &[1; 32], &members);
    let write = |stream: &mut Stream, digest: u8| {
        stream.write(Vec::new(), [0; 32], &mut |_| ([digest; 32], [0; 64]), &All)
    };
    let first = write(&mut stream, 1);
    let renamed = Author {
        account: 1,
        device: 2,
    };
    stream.seat(renamed, &members);
    let second = write(&mut stream, 2);
    if second.header.author != renamed || second.header.turn != 0 {
        return Err(format!(
            "the re-seated device wrote as {:?} at turn {}, not {renamed:?} at 0",
            second.header.author, second.header.turn
        ));
    }
    if !second
        .header
        .references
        .iter()
        .any(|reference| reference.digest == first.header.digest)
    {
        return Err(
            "its first frame under the new author does not name its last as prev".to_owned(),
        );
    }
    Ok("the re-seated device wrote turn 0 under its new author, naming its last frame".to_owned())
}

/// The entries of one audience log of a lone account, signed by its device.
struct Nothing;

impl Held for Nothing {
    fn account(&self, _: &Digest) -> Option<&Log> {
        None
    }

    fn recipients(&self, _: &[u8; seal::KEY_ID]) -> Option<&[Recipient]> {
        None
    }

    fn anchored(&self, _: &Digest) -> Option<&Log> {
        None
    }

    fn holders(&self, _: &[u8; 32]) -> Vec<Digest> {
        Vec::new()
    }

    fn read(&self, _: &Digest) -> bool {
        true
    }
}

fn logged() -> Result<String, String> {
    let refused = |what: &str, error: seal::SealError| format!("{what}: {error:?}");
    let device = Signer::new(&[3; 32]).map_err(|error| refused("a device", error))?;
    let root = Entry::signed(
        &device,
        [0; 32],
        Some(Anchor {
            length: 1,
            tip: [0; 32],
        }),
        Op::Root {
            name: Name::Audience {
                table: "teams".to_owned(),
                row: "t".to_owned(),
            },
            member: seal::layout::Member {
                kind: Kind::Account,
                key: [5; 32],
            },
        },
    )
    .map_err(|error| refused("a root", error))?;
    let log = Log::verify(std::slice::from_ref(&root), &Nothing)
        .map_err(|error| refused("a log", error))?;
    let digest = root.digest().map_err(|error| refused("a digest", error))?;
    if log.digests() != [digest] {
        return Err(format!(
            "a verified audience log of one entry holds {} digest(s), none to anchor a room frame at",
            log.digests().len()
        ));
    }
    Ok("the audience log holds the digest of its entry".to_owned())
}

fn row(table: &str, id: &str, fields: &[(&str, &str)]) -> Image {
    let mut object = Object::with_capacity(fields.len());
    for (name, value) in fields {
        object.insert(*name, Value::String((*value).to_owned()));
    }
    Image::Value {
        table: table.to_owned(),
        row_id: id.to_owned(),
        value: Value::Object(object),
        collaborative: Vec::new(),
        creation_time: 0.0,
    }
}

fn projected() -> Result<String, String> {
    let push = Push {
        mutation_id: "m".to_owned(),
        logical_fingerprint: String::new(),
        commit_seq: 1,
        runtime: Runtime {
            schema_hash: String::new(),
            module_graph_hash: String::new(),
            contract_id: String::new(),
        },
        runtime_at: 0,
        function_name: "f".to_owned(),
        args: Value::Null,
        id_paths: Vec::new(),
        mutation_time: 0.0,
        local_schedules: Vec::new(),
        inserts: Vec::new(),
        counter: 1,
        clock: 0,
        minted: 0,
        fields: vec![
            FieldRow {
                table: "notes".to_owned(),
                row_id: "n1".to_owned(),
                field: "body".to_owned(),
                row: Vec::new(),
                digest: String::new(),
                argument: None,
                expected: None,
            },
            FieldRow {
                table: "notes".to_owned(),
                row_id: "n2".to_owned(),
                field: "body".to_owned(),
                row: Vec::new(),
                digest: String::new(),
                argument: None,
                expected: None,
            },
        ],
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: vec![
            row("notes", "n1", &[("space", "s1"), ("title", "a")]),
            row("notes", "n2", &[("space", "s2"), ("title", "b")]),
            row("secrets", "x", &[("pin", "1234")]),
            row("spaces", "s1", &[("name", "ours")]),
            Image::Deleted {
                table: "notes".to_owned(),
                row_id: "n3".to_owned(),
            },
        ],
        unset: Vec::new(),
        revision_checkpoints: Vec::new(),
    };
    let ours = |table: &str, id: &str, value: Option<&Value>| -> bool {
        (table == "spaces" && id == "s1")
            || (table == "notes"
                && matches!(value, Some(Value::Object(object))
                    if object.get("space") == Some(&Value::String("s1".to_owned()))))
    };
    let mut cells = Cells::default();
    let writes = cells.project(&push, &ours);
    let expected = 4;
    if writes.len() != expected {
        return Err(format!(
            "the frame holds {} writes, not the {expected} of the room's rows (n1 space, title and body; s1 name)",
            writes.len()
        ));
    }
    Ok(format!(
        "{expected} writes of the room's rows framed, none of another table or room"
    ))
}

pub(super) fn run() -> bool {
    let mut green = true;
    for (name, outcome) in [
        ("withheld", withheld()),
        ("around", around()),
        ("refused", refused()),
        ("leased", leased()),
        ("projected", projected()),
        ("silenced", silenced()),
        ("relayed", relayed()),
        ("reseated", reseated()),
        ("logged", logged()),
    ] {
        match outcome {
            Ok(said) => println!("rooms session {name}: green, {said}"),
            Err(why) => {
                println!("rooms session {name}: RED {why}");
                green = false;
            }
        }
    }
    green
}
