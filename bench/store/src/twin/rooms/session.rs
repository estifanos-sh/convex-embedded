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
//! - **bounded**: a body crosses whole to every member of the room, whatever its queries returned;
//! - **projected**: a record's frame holds its writes to the room's rows alone, nothing of another
//!   table or room;
//! - **silenced**: heads queued for a member behind an unacknowledged message are dropped when a
//!   delete removes it, not sent on its acknowledgement;
//! - **relayed**: a frame anchored past the log an end's `hello` showed is held back from it by
//!   its writer; sent regardless, it is placed by none there and relayed to no one at once, as a
//!   chain relays none;
//! - **reseated**: a device the logs seat as a new author writes from turn 0 under it, its first
//!   frame naming its last as `prev`;
//! - **logged**: a verified audience log holds the digest of every entry, which its members'
//!   room frames anchor at;
//! - **headed**: a frame whose body its sender no longer held crosses as its signed header and is
//!   held so, placing nothing, and places once its body arrives;
//! - **summed**: a count's write frames as the sum of its differences, not as a reset;
//! - **claimed**: a write over a cell another account's frame holds placed and undecided claims
//!   that record, by its principal, signed header and the cell in plain, and no other cell.

use remote::link::room::Resolve;
use std::collections::{BTreeMap, VecDeque};

use remote::link::room::{
    Author, Device, Member, Message, Motion, Named, Out, Principal, Stream, statement,
};
use seal::layout::{Anchor, Entry, Kind, Name, Op};
use seal::{Device as Signer, Held, Log, Recipient};
use sequence::room::Era;
use storage::push::{FieldRow, Image, Push, Runtime};
use storage::room::Effect;
use value::{Digest, Object, Value};

const ROOM: [u8; 32] = [7; 32];
const NAME: &str = "s1";

/// The device key of `account`'s one device, whose seed signs its deletes.
fn key(account: u8) -> [u8; 32] {
    seal::Seed::take(vec![account; 32]).map_or([account; 32], |seed| seed.key())
}

/// The stream of `account`'s device among `members`, its order in a store of its own.
fn end(account: u8, members: &[Member]) -> Stream {
    Stream::new(
        (
            super::memory(),
            remote::link::room::Scope::Audience {
                audience: NAME.to_owned(),
            },
        ),
        ROOM,
        key(account),
        author(account),
        &[account; 32],
        members,
        (
            tables(),
            std::rc::Rc::new(
                |_: &Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false),
            ),
        ),
    )
}

/// The world's cell `cell` by name: the title of its own row of `notes`.
fn cell(cell: u32) -> Named {
    Named {
        table: "notes".to_owned(),
        row: format!("c{cell}"),
        field: "title".to_owned(),
        own: false,
        effect: Effect::Reset,
        epoch: None,
        motion: Motion::Stay,
        value: None,
    }
}

/// What `end` renders at the world's cell `at`.
fn shown(end: &Stream, at: u32) -> Option<storage::room::Rendered> {
    let named = cell(at);
    end.render(&named.table, &named.row, &named.field)
        .expect("render room")
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

/// What the session's schema lets its room's frames write: `spaces`, the audience, and `notes`,
/// whose `body` and `likes` are collaborative.
fn tables() -> remote::link::room::Tables {
    [
        ("spaces", &[][..]),
        ("teams", &[][..]),
        ("notes", &["body", "likes"][..]),
    ]
    .into_iter()
    .map(|(table, merged)| {
        (
            table.to_owned(),
            merged.iter().map(|field| (*field).to_owned()).collect(),
        )
    })
    .collect()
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
            .map(|account| end(account, &members))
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
            drop(end.linked(at_a, &key_b).expect("room event"));
        }
        if let Some(end) = self.ends.get_mut(b) {
            drop(end.linked(at_b, &key_a).expect("room event"));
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
                Out::Fence | Out::Refuse { .. } | Out::Fault { .. } => {}
            }
        }
    }

    fn pump(&mut self) {
        for end in 0..self.ends.len() {
            self.collect(end);
        }
        while self.step() {}
    }

    /// `end`'s `rejected` of its frame at `turn`, signed by its device key and taken off the link
    /// to `to` alone, through the stream's own check of the signature; whether `to` took it.
    fn reject(&mut self, end: usize, to: usize, turn: u32) -> bool {
        let account = u8::try_from(end + 1).unwrap_or(0);
        let digest = self.ends.get(end).and_then(|stream| {
            stream
                .room(|room| {
                    room.header(author(account), turn)
                        .map(|(header, signature)| (header.clone(), *signature))
                })
                .flatten()
                .map(|(header, _)| header.digest)
        });
        let (Some(digest), Some(signer)) = (digest, seal::Seed::take(vec![account; 32])) else {
            return false;
        };
        let Some(at) = self
            .links
            .iter()
            .find(|((near, _), (far, _))| *near == to && *far == end)
            .map(|((_, at), _)| *at)
        else {
            return false;
        };
        let Some(stream) = self.ends.get_mut(to) else {
            return false;
        };
        let before = stream.counts.verdicts;
        drop(
            stream
                .received(
                    at,
                    Message::Rejected {
                        author: author(account),
                        turn,
                        signature: signer.said(&statement(&digest)),
                    },
                )
                .expect("room event"),
        );
        let taken = stream.counts.verdicts > before;
        self.collect(to);
        taken
    }

    /// The oldest message in flight delivered; whether there was one.
    fn step(&mut self) -> bool {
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
            drop(end.received(at, message).expect("room event"));
        }
        self.collect(to);
        true
    }

    fn write(&mut self, end: usize, cell: u32) {
        self.compose(end, cell);
        self.pump();
    }

    /// `end`'s own write, its messages collected and none delivered.
    fn compose(&mut self, end: usize, cell: u32) {
        if let Some(stream) = self.ends.get_mut(end) {
            let turn = u8::try_from(
                stream
                    .room(storage::room::Room::vector)
                    .unwrap_or_default()
                    .len(),
            )
            .unwrap_or(0);
            let writes = stream
                .number(&[self::cell(cell)])
                .expect("number room writes");
            stream
                .write(
                    writes,
                    [u8::try_from(cell).unwrap_or(0); 32],
                    Principal::default(),
                    &mut |header| {
                        let mut digest = [0; 32];
                        digest[0] = u8::try_from(header.author.account).unwrap_or(0);
                        digest[1] = u8::try_from(header.turn).unwrap_or(0);
                        digest[2] = turn;
                        digest[3] = 0xaa;
                        (digest, [0; 64])
                    },
                )
                .expect("write room frame");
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
    world.pump();
    if let Some(end) = world.ends.get_mut(0) {
        let signer = seal::Seed::take(vec![1; 32]);
        drop(
            end.deleted(&[103; 32], 0, &mut |digest| {
                signer
                    .as_ref()
                    .map_or([0; 64], |signer| signer.roomed(digest))
            })
            .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    world.write(0, 1);
    world.write(0, 2);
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
    world.pump();
    world.write(0, 1);
    if world.got(2, author(1)) > 0 {
        return Err("the withholding relayer forwarded a frame".to_owned());
    }
    let mut events = 0;
    while world.ends.get(2).is_none_or(|end| {
        end.room(storage::room::Room::vector)
            .unwrap_or_default()
            .iter()
            .all(|(by, _)| *by != author(1))
    }) {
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
        world.pump();
    }
    Ok(format!(
        "the author's frame reached the taker past the withholder in {events} session event(s)"
    ))
}

fn refused() -> Result<String, String> {
    let mut world = World::new(4);
    world.link(0, 1);
    world.link(0, 2);
    world.pump();
    world.write(0, 5);
    if !world.reject(0, 1, 0) {
        return Err("the member did not take the author's signed verdict".to_owned());
    }
    world.link(2, 1);
    world.pump();
    let shown = world
        .ends
        .get(1)
        .map(|end| shown(end, 5).unwrap_or_default().standing);
    if let Some(Some(standing)) = shown {
        return Err(format!(
            "the refused write renders again as {standing:?} once a peer streams it back"
        ));
    }
    world.link(1, 3);
    world.pump();
    let relayed = world.got(3, author(1));
    if relayed > 0 {
        return Err(format!(
            "the end holding the refusal relayed the refused frame {relayed} time(s)"
        ));
    }
    Ok("the refused write stays out at its holder and is relayed to no one".to_owned())
}

fn bounded() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(0, 2);
    world.pump();
    world.write(0, 1);
    let bodies = |end: usize| {
        world.got.get(end).map_or((0, 0), |got| {
            let bodies = got.iter().filter(|(_, body)| *body).count();
            (bodies, got.len() - bodies)
        })
    };
    let ((b_bodies, b_headers), (c_bodies, c_headers)) = (bodies(1), bodies(2));
    let placed = (1..3)
        .filter(|end| {
            world
                .ends
                .get(*end)
                .is_some_and(|end| shown(end, 1).unwrap_or_default().standing.is_some())
        })
        .count();
    if (b_bodies, b_headers, c_bodies, c_headers, placed) != (1, 0, 1, 0, 2) {
        return Err(format!(
            "members got {b_bodies} and {c_bodies} bodies, {b_headers} and {c_headers} headers alone; {placed} placed the write (1, 1, 0, 0, 2 expected)"
        ));
    }
    Ok("the body crossed whole to every member and placed at each".to_owned())
}

fn silenced() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(0, 2);
    world.pump();
    world.compose(1, 1);
    world.compose(1, 2);
    world.step();
    world.step();
    if let Some(end) = world.ends.get_mut(0) {
        let signer = seal::Seed::take(vec![1; 32]);
        drop(
            end.deleted(&[103; 32], 0, &mut |digest| {
                signer
                    .as_ref()
                    .map_or([0; 64], |signer| signer.roomed(digest))
            })
            .map_err(|error| error.to_string())?,
        );
    }
    world.collect(0);
    world.pump();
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
    world.pump();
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
    world.pump();
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.order(|room, landings| room.extend(Era::default(), [1; 32], landings))
                .map_err(|error| error.to_string())?,
        );
    }
    world.write(0, 1);
    let held_back = world.got(1, author(1));
    if held_back > 0 {
        return Err(format!(
            "the writer streamed {held_back} frame(s) anchored past the log the relayer's hello showed"
        ));
    }
    let (Some(frame), Some(link)) = (
        world
            .ends
            .first()
            .and_then(|end| end.room(|room| room.frame(author(1), 0)).flatten()),
        world
            .links
            .iter()
            .find_map(|((end, link), (far, _))| (*end == 0 && *far == 1).then_some(*link)),
    ) else {
        return Err("the writer holds no frame or no link to the relayer".to_owned());
    };
    let writes = world
        .ends
        .first_mut()
        .map(|end| end.spell(&frame).expect("spell frame"));
    world.flight.push_back((
        0,
        link,
        Message::Frame {
            header: frame.header,
            signature: frame.signature,
            writes,
        },
    ));
    world.pump();
    let waits = world.ends.get(1).map_or(0, |end| {
        end.room(storage::room::Room::waits).unwrap_or_default()
    });
    if waits != 1 {
        return Err(format!("the relayer holds {waits} waiting frame(s), not 1"));
    }
    let relayed = world.got(2, author(1));
    if relayed > 0 {
        return Err(format!(
            "the relayer sent {relayed} frame(s) anchored past the log it holds"
        ));
    }
    Ok("the writer holds back a frame anchored past the relayer's log; sent regardless, it waits at the relayer and crosses to no one".to_owned())
}

fn reseated() -> Result<String, String> {
    let members = members(2);
    let mut stream = end(1, &members);
    let write = |stream: &mut Stream, digest: u8| {
        stream
            .write(Vec::new(), [0; 32], Principal::default(), &mut |_| {
                ([digest; 32], [0; 64])
            })
            .expect("write room frame")
    };
    let Some(first) = write(&mut stream, 1) else {
        return Err("the device wrote no frame".to_owned());
    };
    let renamed = Author {
        account: 1,
        device: 2,
    };
    drop(
        stream
            .seat(renamed, &members)
            .map_err(|error| error.to_string())?,
    );
    let Some(second) = write(&mut stream, 2) else {
        return Err("the re-seated device wrote no frame".to_owned());
    };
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
            public: None,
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
    let ours = |table: &str, id: &str, value: Option<&Value>| {
        Ok((table == "spaces" && id == "s1")
            || (table == "notes"
                && matches!(value, Some(Value::Object(object))
                    if object.get("space") == Some(&Value::String("s1".to_owned())))))
    };
    let written = storage::Writes {
        images: push.after_images.clone(),
        unset: Vec::new(),
    };
    let writes = end(1, &members(2))
        .project((&push, &written, &[]), &ours)
        .map_err(|error| error.to_string())?;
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

fn headed() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    world.compose(0, 0);
    world.flight.clear();
    let (header, signature) = world
        .ends
        .first()
        .and_then(|end| {
            end.room(|room| {
                room.header(author(1), 0)
                    .map(|(header, signature)| (header.clone(), *signature))
            })
            .flatten()
        })
        .ok_or("the writer holds no header")?;
    let at = world
        .links
        .iter()
        .find(|((near, _), (far, _))| (*near, *far) == (1, 0))
        .map(|((_, at), _)| *at)
        .ok_or("no link")?;
    if let Some(end) = world.ends.get_mut(1) {
        drop(
            end.received(
                at,
                Message::Frame {
                    header,
                    signature,
                    writes: None,
                },
            )
            .map_err(|error| error.to_string())?,
        );
    }
    let writer = author(1);
    let reader = world.ends.get(1).ok_or("no reader")?;
    let held = reader
        .room(|room| {
            room.header(writer, 0)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
        .is_some();
    let unplaced = shown(reader, 0).unwrap_or_default().standing.is_none();
    if !held || !unplaced {
        return Err(format!(
            "after the header alone: held {held}, nothing placed {unplaced} (both expected)"
        ));
    }
    let frames = world
        .ends
        .first()
        .ok_or("no writer")?
        .room(|room| room.chain(writer, 0))
        .unwrap_or_default();
    let frame = frames.first().ok_or("the writer holds no frame")?;
    let named = world
        .ends
        .first_mut()
        .map_or_default(|end| end.spell(frame).expect("spell frame"));
    let reader = world.ends.get_mut(1).ok_or("no reader")?;
    let keyed = storage::room::Frame {
        header: frame.header.clone(),
        signature: frame.signature,
        writes: reader.number(&named).map_err(|error| error.to_string())?,
        motions: Vec::new(),
        values: named.iter().map(|write| write.value.clone()).collect(),
    };
    let taken = reader
        .take(None, &keyed)
        .map_err(|error| error.to_string())?;
    let standing = shown(reader, 0).unwrap_or_default().standing;
    if taken != storage::room::Taken::Placed || standing != Some((writer, 0, 0)) {
        return Err(format!(
            "the body that arrived after its header was {taken:?}, standing {standing:?}"
        ));
    }
    Ok("the header held alone placed nothing; its body placed on arrival".to_owned())
}

fn summed() -> Result<String, String> {
    let count = sequence::fold::Row {
        writer: sequence::Writer([1; sequence::WRITER]),
        counter: 1,
        stamp: 0,
        frontier: sequence::fold::Frontier::default(),
        ops: vec![
            sequence::fold::Op {
                path: Vec::new(),
                form: sequence::fold::Form::Count { diff: 3 },
            },
            sequence::fold::Op {
                path: Vec::new(),
                form: sequence::fold::Form::Count { diff: -1 },
            },
        ],
    };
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
        fields: vec![FieldRow {
            table: "notes".to_owned(),
            row_id: "n1".to_owned(),
            field: "likes".to_owned(),
            row: count.encode(),
            digest: String::new(),
            argument: None,
            expected: None,
        }],
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: Vec::new(),
        unset: Vec::new(),
        revision_checkpoints: Vec::new(),
    };
    let writes = end(1, &members(2))
        .project((&push, &storage::Writes::default(), &[]), &|table, _, _| {
            Ok(table == "notes")
        })
        .map_err(|error| error.to_string())?;
    let effects: Vec<Effect> = writes.iter().map(|write| write.effect).collect();
    if effects != [Effect::Sum(2)] {
        return Err(format!(
            "a count's +3 and -1 framed as {effects:?}, not one sum of 2"
        ));
    }
    Ok("a count's +3 and -1 framed as one sum of 2".to_owned())
}

fn claimed() -> Result<String, String> {
    let members = members(2);
    let mut ours = end(1, &members);
    let mut theirs = end(2, &members);
    drop(ours.linked(1, &key(2)).map_err(|error| error.to_string())?);
    drop(
        theirs
            .linked(2, &key(1))
            .map_err(|error| error.to_string())?,
    );
    let hello: Vec<Out> = ours.effects().collect();
    for out in hello {
        if let Out::Send { message, .. } = out {
            let bytes = ours.encode(&message);
            drop(theirs.bytes(2, &bytes).map_err(|error| error.to_string())?);
        }
    }
    let title = |row: &str| Named {
        table: "notes".to_owned(),
        row: row.to_owned(),
        field: "title".to_owned(),
        own: false,
        effect: Effect::Reset,
        epoch: None,
        motion: Motion::Stay,
        value: None,
    };
    let signer = seal::Seed::take(vec![2; 32]).ok_or("no seed")?;
    let principal = Principal {
        writer: [2; 17],
        counter: 7,
    };
    theirs
        .frame(&[title("n1")], principal, &mut |digest| {
            signer.roomed(digest)
        })
        .map_err(|error| error.to_string())?;
    let sent: Vec<Out> = theirs.effects().collect();
    for out in sent {
        if let Out::Send { message, .. } = out
            && matches!(*message, Message::Frame { .. })
        {
            let bytes = theirs.encode(&message);
            drop(ours.bytes(1, &bytes).map_err(|error| error.to_string())?);
        }
    }
    let claims = ours
        .claims(&[title("n1"), title("n2")], "m1")
        .map_err(|error| error.to_string())?;
    let cells: Vec<(String, String, String)> = claims
        .iter()
        .flat_map(|claim| claim.cells.iter().cloned())
        .collect();
    let named = claims.first().map(|claim| claim.principal);
    if claims.len() != 1
        || named != Some(principal)
        || cells != [("notes".to_owned(), "n1".to_owned(), "title".to_owned())]
    {
        return Err(format!(
            "{} claim(s), principal {named:?}, cells {cells:?}; one of (writer 2, counter 7) over notes/n1.title expected",
            claims.len()
        ));
    }
    Ok("one claim of the foreign record by its principal, over the one cell it held".to_owned())
}

pub(super) fn run() -> bool {
    let mut green = true;
    for (name, outcome) in [
        ("withheld", withheld()),
        ("around", around()),
        ("refused", refused()),
        ("bounded", bounded()),
        ("projected", projected()),
        ("silenced", silenced()),
        ("relayed", relayed()),
        ("reseated", reseated()),
        ("logged", logged()),
        ("headed", headed()),
        ("summed", summed()),
        ("claimed", claimed()),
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
