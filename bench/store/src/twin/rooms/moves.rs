//! Rows moving between rooms over the device's own room streams (docs/spec/sync/peers.yaml,
//! Departed, Projected, Ranked): each end a device of its own account holding one
//! `remote::link::room::Stream` a room it is a member of, frames crossing between ends as the wire
//! carries them, verified under the senders' device keys, in an order each seed chooses.
//! `twin rooms moves [seed]`. Seeds:
//!
//! - **committed**: a record whose after-image names the row's new room departs the old room the
//!   store's own commit met the row in, and arrives in the new one naming that departure, the
//!   row's other fields its whole state; a record leaving the row where it was frames no move; the
//!   arrival stands at the mover alone until the landing states its epoch at the co-member;
//! - **departed**: a move frames into the old room the row's id alone, a write naming no field;
//!   the mover withholds the row, a co-member that takes it keeps showing the row until a landing,
//!   and after the move's rejection shows it as before;
//! - **edited** (move then edit): the move stands at neither co-member until its landing; then the
//!   mover's later edit, naming its arrival, stands above the arrival's landed state at both ends,
//!   whichever order each took them in;
//! - **epoch** (`departed_unrendered`): two ends of the new room the landing puts in the second
//!   arrival's epoch render no write stated in the departed one, however deep;
//! - **concurrent**: two members move one row at once; an end holding both arrivals renders the row
//!   in neither, every end of the old room picks one departure, the loser withdraws its arrival,
//!   and the landing puts the row in the winner's epoch;
//! - **sealed**: a move of a row whose sealed field the mover's run sealed again to the new room
//!   carries that envelope in the arrival alone, no byte of the old one in either frame, and the
//!   new room's end shows it once the landing states the arrival's epoch; the sealing again and
//!   the deployment's swap are `bench-core scale paired`'s `relocated`;
//! - **orders**: an arrival, a co-member's departure of its epoch, the arrival's withdrawal and the
//!   landing, taken in each of their 24 orders, leave the presence the landing states; two epochs,
//!   each departed, and the landing, in all 120 orders, likewise;
//! - **late**: an end holding a row's arrival as its header alone decides a write stated in the
//!   arrival's epoch at the row's landing, as an end holding the arrival whole does;
//! - **decided**: two epochs' moves decided by landings in the commit order and in 1208-b R1's
//!   D, A2, A1, D2 leave the departer, a co-member and a late joiner in the last landing's epoch;
//! - **withheld**: an end that holds a co-member's departure and no landing keeps the row, and
//!   holds the row's undecided frames until a signed fact decides them.

use remote::link::room::Resolve;
use std::collections::BTreeMap;

use remote::link::room::{
    Author, Device, Epoch, Member, Message, Motion, Named, Presence, Principal, Stream, frames,
    statement,
};
use storage::push::{Image, Push, Runtime};
use storage::room::{Effect, Frame, Shown};
use value::{Object, Value};

const TABLE: &str = "notes";
const ROW: &str = "n1";

fn seed(account: u8) -> Option<seal::Seed> {
    seal::Seed::take(vec![account; 32])
}

fn key(account: u8) -> [u8; 32] {
    seed(account).map_or([account; 32], |seed| seed.key())
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

fn scope(room: &str) -> sequence::room::Scope {
    sequence::room::Scope::Audience {
        audience: room.to_owned(),
    }
}

fn write(field: &str) -> Named {
    Named {
        table: TABLE.to_owned(),
        row: ROW.to_owned(),
        field: field.to_owned(),
        own: false,
        effect: Effect::Reset,
        epoch: None,
        motion: Motion::Stay,
        value: None,
    }
}

/// The ends, each one account's device, and the rooms each holds a stream of; a link between two
/// ends of one room numbered `1 + far account` at each end.
struct World {
    ends: BTreeMap<u8, BTreeMap<&'static str, Stream>>,
}

impl World {
    /// `rooms`, each its name and its member accounts.
    fn new(rooms: &[(&'static str, &[u8])]) -> Self {
        let mut ends: BTreeMap<u8, BTreeMap<&'static str, Stream>> = BTreeMap::new();
        let mut stores: BTreeMap<u8, std::sync::Arc<storage::EmbeddedStore>> = BTreeMap::new();
        for (name, accounts) in rooms {
            let members: Vec<Member> = accounts
                .iter()
                .map(|account| Member {
                    root: [100 + account; 32],
                    admitted: [200 + account; 32],
                    devices: vec![Device {
                        key: key(*account),
                        author: author(*account),
                    }],
                })
                .collect();
            for account in *accounts {
                let store = stores.entry(*account).or_insert_with(super::memory);
                let mut stream = Stream::new(
                    (
                        std::sync::Arc::clone(store),
                        remote::link::room::Scope::Audience {
                            audience: (*name).to_owned(),
                        },
                    ),
                    [7; 32],
                    key(*account),
                    author(*account),
                    &[*account; 32],
                    &members,
                    (
                        std::iter::once((TABLE.to_owned(), std::collections::BTreeSet::new()))
                            .collect(),
                        std::rc::Rc::new(
                            |_: &Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false),
                        ),
                    ),
                );
                for far in *accounts {
                    if far != account {
                        drop(
                            stream
                                .linked(1 + u32::from(*far), &key(*far))
                                .expect("room event"),
                        );
                    }
                }
                stream.effects().for_each(drop);
                ends.entry(*account).or_default().insert(name, stream);
            }
        }
        Self { ends }
    }

    fn stream(&mut self, account: u8, room: &str) -> Result<&mut Stream, String> {
        self.ends
            .get_mut(&account)
            .and_then(|rooms| rooms.get_mut(room))
            .ok_or_else(|| format!("account {account} holds no stream of {room}"))
    }

    fn held(&mut self, account: u8, room: &str) -> Result<&mut Stream, String> {
        self.stream(account, room)
    }

    /// `account`'s own frame of `named` in `room`, signed by its device key.
    fn frame(&mut self, account: u8, room: &str, named: &[Named]) -> Result<Frame, String> {
        let signer = seed(account).ok_or("no seed")?;
        let stream = self.stream(account, room)?;
        let frame = stream
            .frame(named, Principal::default(), &mut |digest| {
                signer.roomed(digest)
            })
            .map_err(|error| error.to_string())?
            .ok_or("the end wrote no frame")?;
        stream.effects().for_each(drop);
        Ok(frame)
    }

    /// `account` moves the row from `from` to `to`: a departure into `from`, then an arrival into
    /// `to` naming it, carrying `fields`; answers the departure and the arrival.
    fn moved(
        &mut self,
        account: u8,
        from: &str,
        to: &str,
        fields: &[&str],
    ) -> Result<(Frame, Frame), String> {
        let departure = self
            .held(account, from)?
            .departure(TABLE, ROW)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("account {account} holds the row in no epoch of {from}"))?;
        let departed = self.frame(account, from, &[departure])?;
        let mut named: Vec<Named> = fields.iter().map(|field| write(field)).collect();
        Stream::arrival(TABLE, ROW, departed.header.digest, &mut named);
        let arrived = self.frame(account, to, &named)?;
        Ok((departed, arrived))
    }

    /// `frame`, as `from`'s stream of `room` holds it, carried to `to` over the wire.
    fn carry(&mut self, from: u8, to: u8, room: &str, frame: &Frame) -> Result<(), String> {
        let writes = self
            .stream(from, room)?
            .spell(frame)
            .map_err(|error| error.to_string())?;
        let message = Message::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: Some(writes),
        };
        let bytes = self.stream(from, room)?.encode(&message);
        let stream = self.stream(to, room)?;
        drop(
            stream
                .bytes(1 + u32::from(from), &bytes)
                .map_err(|error| error.to_string())?,
        );
        stream.effects().for_each(drop);
        Ok(())
    }

    /// `frame`'s signed header alone carried from `from` to `to`, as an end that pruned its body
    /// sends a decided frame (docs/spec/sync/peers.yaml, Forked).
    fn header(&mut self, from: u8, to: u8, room: &str, frame: &Frame) -> Result<(), String> {
        let message = Message::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: None,
        };
        let bytes = self.stream(from, room)?.encode(&message);
        let stream = self.stream(to, room)?;
        drop(
            stream
                .bytes(1 + u32::from(from), &bytes)
                .map_err(|error| error.to_string())?,
        );
        stream.effects().for_each(drop);
        Ok(())
    }

    /// `from`'s `rejected` of its `frame` in `room`, signed by its device key and carried to `to`
    /// over the wire; answers its bytes there.
    fn reject(&mut self, from: u8, to: u8, room: &str, frame: &Frame) -> Result<usize, String> {
        let signer = seed(from).ok_or("no seed")?;
        let message = Message::Rejected {
            author: frame.header.author,
            turn: frame.header.turn,
            signature: signer.said(&statement(&frame.header.digest)),
        };
        let bytes = self.stream(from, room)?.encode(&message);
        let stream = self.stream(to, room)?;
        let before = stream.counts.verdicts;
        drop(
            stream
                .bytes(1 + u32::from(from), &bytes)
                .map_err(|error| error.to_string())?,
        );
        stream.effects().for_each(drop);
        if stream.counts.verdicts == before {
            return Err(format!(
                "account {to} did not take account {from}'s signed verdict"
            ));
        }
        Ok(bytes.len())
    }

    /// `frame`'s bytes on the wire as `account`'s stream of `room` sends it, its body whole.
    fn bytes(&mut self, account: u8, room: &str, frame: &Frame) -> Result<usize, String> {
        let writes = self
            .stream(account, room)?
            .spell(frame)
            .map_err(|error| error.to_string())?;
        let message = Message::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: Some(writes),
        };
        Ok(self.stream(account, room)?.encode(&message).len())
    }

    /// The standing reset of the row's `field` at `account`'s end of `room`, as `(account, turn)`.
    fn standing(
        &mut self,
        account: u8,
        room: &str,
        field: &str,
    ) -> Result<Option<(u32, u32)>, String> {
        Ok(self
            .held(account, room)?
            .render(TABLE, ROW, field)
            .map_err(|error| error.to_string())?
            .and_then(|rendered| rendered.standing)
            .map(|(author, turn, _)| (author.account, turn)))
    }

    fn presence(&mut self, account: u8, room: &str) -> Result<Presence, String> {
        self.held(account, room)?
            .presence(TABLE, ROW)
            .map_err(|error| error.to_string())
    }

    /// The deployment's answer of the row's plain unit landed at `account`'s end of `room`: its
    /// marks taking in `taken`, its epoch the arrival `epoch` opened (docs/spec/sync/peers.yaml,
    /// Departed, Ranked).
    fn land(
        &mut self,
        account: u8,
        room: &str,
        taken: &[&Frame],
        epoch: Option<&Frame>,
    ) -> Result<(), String> {
        let mut marks = sequence::room::Marks::default();
        for frame in taken {
            marks.take(&scope(room), frame.header.author, frame.header.turn);
        }
        let unit = (String::new(), marks, Vec::new(), epoch.map(opened));
        let stream = self.stream(account, room)?;
        drop(
            stream
                .land(&[(TABLE, ROW, std::slice::from_ref(&unit))])
                .map_err(|error| error.to_string())?,
        );
        stream.effects().for_each(drop);
        Ok(())
    }

    /// Whether `account`'s end of `room` holds `frame` undecided.
    fn live(&mut self, account: u8, room: &str, frame: &Frame) -> Result<bool, String> {
        Ok(self
            .stream(account, room)?
            .room(|room| room.live(frame.header.author, frame.header.turn))
            .unwrap_or_default())
    }
}

/// The epoch the arrival `frame` opens.
const fn opened(frame: &Frame) -> Epoch {
    Epoch {
        author: frame.header.author,
        turn: frame.header.turn,
        digest: frame.header.digest,
    }
}

/// A record committing the row with its audience field `space` naming `room`.
fn push(counter: u64, room: &str) -> Push {
    let mut object = Object::with_capacity(2);
    object.insert("space", Value::String(room.to_owned()));
    object.insert("title", Value::String(format!("t{counter}")));
    Push {
        mutation_id: format!("m{counter}"),
        logical_fingerprint: String::new(),
        commit_seq: i64::try_from(counter).unwrap_or(0),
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
        counter,
        clock: 0,
        minted: 0,
        fields: Vec::new(),
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: vec![Image::Value {
            table: TABLE.to_owned(),
            row_id: ROW.to_owned(),
            value: Value::Object(object),
            collaborative: Vec::new(),
            creation_time: 0.0,
        }],
        unset: Vec::new(),
        revision_checkpoints: Vec::new(),
    }
}

/// What the commit of `push` frames at `account`'s end, through `remote::link::room::frames` as
/// `kernel::Rooms::committed` calls it: each room's frame.
fn commit(world: &mut World, account: u8, push: &Push) -> Result<Vec<(String, Frame)>, String> {
    let signer = seed(account).ok_or("no seed")?;
    let held = world
        .ends
        .get_mut(&account)
        .ok_or_else(|| format!("no account {account}"))?;
    let names: Vec<&'static str> = held.keys().copied().collect();
    let mut streams: Vec<&mut Stream> = held.values_mut().collect();
    let ours = |at: usize, table: &str, _: &str, value: Option<&Value>| {
        Ok(table == TABLE
            && names.get(at).is_some_and(|room| {
                matches!(value, Some(Value::Object(object))
                    if object.get("space") == Some(&Value::String((*room).to_owned())))
            }))
    };
    let mut framed = Vec::new();
    let written = storage::Writes {
        images: push.after_images.clone(),
        unset: push.unset.clone(),
    };
    super::framed_all(&mut streams, |event, streams| {
        frames(
            event,
            streams,
            (push, &written, &[]),
            &ours,
            &mut |at, stream, order, named| {
                let frame = stream.framing(order, named, Principal::default(), &mut |digest| {
                    signer.roomed(digest)
                })?;
                let digest = frame.header.digest;
                framed.push((names.get(at).copied().unwrap_or("?").to_owned(), frame));
                Some(digest)
            },
        )
    });
    Ok(framed)
}

fn committed() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 3])]);
    let first = commit(&mut world, 1, &push(1, "sA"))?;
    let stayed = commit(&mut world, 1, &push(2, "sA"))?;
    let moved = commit(&mut world, 1, &push(3, "sB"))?;
    let rooms = |frames: &[(String, Frame)]| -> Vec<(String, usize)> {
        frames
            .iter()
            .map(|(room, frame)| (room.clone(), frame.writes.len()))
            .collect()
    };
    let seen = (rooms(&first), rooms(&stayed), rooms(&moved));
    let expected = (
        vec![("sA".to_owned(), 2)],
        vec![("sA".to_owned(), 2)],
        vec![("sA".to_owned(), 1), ("sB".to_owned(), 3)],
    );
    if seen != expected {
        return Err(format!(
            "frames by room and writes: {seen:?}; {expected:?} expected (the move a departure of the row alone into sA, an arrival with its space and title into sB)"
        ));
    }
    let arrival = moved
        .iter()
        .find(|(room, _)| room == "sB")
        .map(|(_, frame)| frame.clone())
        .ok_or("no arrival")?;
    world.carry(1, 3, "sB", &arrival)?;
    let held = (world.presence(3, "sB")?, world.standing(3, "sB", "title")?);
    let mine = world.presence(1, "sB")?;
    world.land(3, "sB", &[&arrival], Some(&arrival))?;
    let here = world.presence(3, "sB")?;
    let decided = !world.live(3, "sB", &arrival)?;
    let left = world.presence(1, "sA")?;
    if held != (Presence::Here(None), None)
        || mine != Presence::Here(Some(opened(&arrival)))
        || here != Presence::Here(Some(opened(&arrival)))
        || !decided
        || left != Presence::Departed
    {
        return Err(format!(
            "the new room's end holds the row {:?} showing {:?} before the landing (Here(None), none expected), {here:?} after it, the arrival taken in {decided}; the mover holds it {mine:?}, its old room {left:?}",
            held.0, held.1
        ));
    }
    let departure = moved
        .iter()
        .find(|(room, _)| room == "sA")
        .map(|(_, frame)| frame.clone())
        .ok_or("no departure")?;
    let bytes = (
        world.bytes(1, "sA", &stayed.first().ok_or("no stay")?.1)?,
        world.bytes(1, "sA", &departure)?,
        world.bytes(1, "sB", &arrival)?,
    );
    let wide = World::new(&[("sA", &[1]), ("sB", &(1..=40).collect::<Vec<u8>>())]);
    let mut wide = wide;
    commit(&mut wide, 1, &push(1, "sA"))?;
    let far = commit(&mut wide, 1, &push(2, "sB"))?;
    let widened: Vec<usize> = far
        .iter()
        .map(|(room, frame)| wide.bytes(1, room, frame))
        .collect::<Result<_, String>>()?;
    let tagged = commit(&mut world, 1, &push(4, "sB"))?;
    let tag = world.bytes(1, "sB", &tagged.first().ok_or("no edit")?.1)?;
    Ok(format!(
        "the move's commit framed the departure (1 write) into sA and the arrival (3 writes) into sB; a commit leaving the row in sA framed no move; wire bytes: a plain edit of space and title {}, the departure {}, the arrival {}, the same move into a room of 40 accounts {widened:?}, an edit of space and title stating the epoch {tag}",
        bytes.0, bytes.1, bytes.2
    ))
}

fn departed() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1, 2]), ("sB", &[1])]);
    let edit = world.frame(2, "sA", &[write("title")])?;
    world.carry(2, 1, "sA", &edit)?;
    let (departure, _) = world.moved(1, "sA", "sB", &["title", "body"])?;
    let named = world
        .held(1, "sA")?
        .departure(TABLE, ROW)
        .map_err(|error| error.to_string())?;
    if named.is_some() {
        return Err("the mover still holds the row in the old room after its departure".to_owned());
    }
    let written = departure.writes.len();
    let mine = world.presence(1, "sA")?;
    world.carry(1, 2, "sA", &departure)?;
    let held = world.presence(2, "sA")?;
    let shown = world.standing(2, "sA", "title")?;
    if written != 1
        || mine != Presence::Departed
        || held != Presence::Here(None)
        || shown != Some((2, 0))
    {
        return Err(format!(
            "the departure wrote {written} cell(s) (1 expected, the row's id alone); the mover holds the row {mine:?} (Departed expected); the old room's end holds it {held:?} showing {shown:?} before any landing (Here(None), account 2's title expected)"
        ));
    }
    let verdict = world.reject(1, 2, "sA", &departure)?;
    let restored = world.presence(2, "sA")?;
    let shown = world.standing(2, "sA", "title")?;
    if restored != (Presence::Here(None)) || shown != Some((2, 0)) {
        return Err(format!(
            "after the move's rejection the old room's end holds the row {restored:?} showing {shown:?} (Here, account 2's title expected)"
        ));
    }
    Ok(format!(
        "the departure wrote the row's id alone; the mover withheld the row, the co-member kept showing its title until a landing, and after the move's rejection ({verdict} B on the wire) it shows it as before"
    ))
}

fn edited() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 3, 4])]);
    let (_, arrival) = world.moved(1, "sA", "sB", &["title", "body"])?;
    let edit = world.frame(1, "sB", &[write("title")])?;
    world.carry(1, 3, "sB", &arrival)?;
    world.carry(1, 3, "sB", &edit)?;
    world.carry(1, 4, "sB", &edit)?;
    world.carry(1, 4, "sB", &arrival)?;
    let mover = author(1).account;
    let edited = Some((mover, edit.header.turn));
    let shown = |world: &mut World| -> Result<[Option<(u32, u32)>; 4], String> {
        Ok([
            world.standing(3, "sB", "title")?,
            world.standing(4, "sB", "title")?,
            world.standing(3, "sB", "body")?,
            world.standing(4, "sB", "body")?,
        ])
    };
    let held = shown(&mut world)?;
    for end in [3, 4] {
        world.land(end, "sB", &[&arrival], Some(&arrival))?;
    }
    let landed = shown(&mut world)?;
    let taken = [
        !world.live(3, "sB", &arrival)?,
        !world.live(4, "sB", &arrival)?,
    ];
    if held != [None; 4] || landed != [edited, edited, None, None] || taken != [true, true] {
        return Err(format!(
            "title and body at the two ends of the new room before the landing: {held:?} (none expected); after it {landed:?}, the arrival taken in {taken:?}; the mover's edit {edited:?} over the landed arrival expected at both"
        ));
    }
    Ok(
        "the move stood at neither end until its landing; then the mover's later edit stood above the arrival's landed state at both ends, in either order"
            .to_owned(),
    )
}

fn epoch() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 3, 4])]);
    let (_, first) = world.moved(1, "sA", "sB", &["title"])?;
    world.carry(1, 3, "sB", &first)?;
    world.land(3, "sB", &[&first], Some(&first))?;
    let mut deep = Vec::new();
    for _ in 0..5 {
        deep.push(world.frame(3, "sB", &[write("body")])?);
    }
    let stale = world.frame(3, "sB", &[write("title")])?;
    let (back, _) = world.moved(1, "sB", "sA", &["title"])?;
    let (_, second) = world.moved(1, "sA", "sB", &["title"])?;
    let mut orders: [Vec<(u8, &Frame)>; 2] = [Vec::new(), Vec::new()];
    for frame in [&first, &back, &second] {
        orders[0].push((1, frame));
    }
    for frame in &deep {
        orders[0].push((3, frame));
    }
    orders[0].push((3, &stale));
    orders[1] = orders[0].iter().rev().copied().collect();
    for (end, order) in [4, 3].into_iter().zip(&orders) {
        for (from, frame) in order {
            if end != *from {
                world.carry(*from, end, "sB", frame)?;
            }
        }
    }
    for end in [3, 4] {
        world.land(end, "sB", &[&first, &back, &second], Some(&second))?;
    }
    let shown = [
        world.standing(3, "sB", "title")?,
        world.standing(4, "sB", "title")?,
    ];
    let stood = [world.presence(3, "sB")?, world.presence(4, "sB")?];
    let here = Presence::Here(Some(opened(&second)));
    let stale_live = world.live(3, "sB", &stale)?;
    let depth = stale.header.depth();
    if shown != [None, None] || stood != [here, here] || !stale_live {
        return Err(format!(
            "the title at the two ends: {shown:?}, the row standing {stood:?}; the second arrival's epoch {here:?} expected at both, the departed epoch's undecided write at depth {depth} (live {stale_live}) standing at neither"
        ));
    }
    Ok(format!(
        "both ends stood in the second arrival's epoch the landing stated after opposite orders; the departed epoch's undecided write at depth {depth} rendered at neither"
    ))
}

fn concurrent() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1, 2]), ("sB", &[1, 2, 3])]);
    let (one, arrived_one) = world.moved(1, "sA", "sB", &["title"])?;
    let (two, arrived_two) = world.moved(2, "sA", "sB", &["title"])?;
    world.carry(1, 3, "sB", &arrived_one)?;
    world.carry(2, 3, "sB", &arrived_two)?;
    let held = world.presence(3, "sB")?;
    let shown = world.standing(3, "sB", "title")?;
    if held != Presence::Here(None) || shown.is_some() {
        return Err(format!(
            "an end holding two live arrivals before any landing holds the row {held:?} showing {shown:?} (Here(None), none expected: it renders in neither)"
        ));
    }
    world.carry(1, 2, "sA", &one)?;
    world.carry(2, 1, "sA", &two)?;
    let lost: Vec<(u8, Vec<[u8; 32]>)> = [1, 2]
        .into_iter()
        .map(|account| {
            Ok((
                account,
                world
                    .stream(account, "sA")?
                    .lost()
                    .expect("read lost departures"),
            ))
        })
        .collect::<Result<_, String>>()?;
    let losers: Vec<u8> = lost
        .iter()
        .filter(|(_, lost)| !lost.is_empty())
        .map(|(account, _)| *account)
        .collect();
    let [loser] = losers[..] else {
        return Err(format!("{losers:?} lost; exactly one mover expected"));
    };
    let winner: u8 = if loser == 1 { 2 } else { 1 };
    let digest = lost
        .iter()
        .find(|(account, _)| *account == loser)
        .and_then(|(_, lost)| lost.first().copied())
        .ok_or("no lost departure")?;
    let signer = seed(loser).ok_or("no seed")?;
    let withdrawal = world
        .stream(loser, "sB")?
        .withdraw(&digest, &mut |digest| signer.roomed(digest))
        .map_err(|error| error.to_string())?
        .ok_or("the loser holds no arrival naming its lost departure")?;
    world.stream(loser, "sB")?.effects().for_each(drop);
    world.carry(loser, 3, "sB", &withdrawal)?;
    let won = if winner == 1 {
        &arrived_one
    } else {
        &arrived_two
    };
    let withdrawn = world.standing(3, "sB", "title")?;
    world.land(3, "sB", &[won], Some(won))?;
    let here = world.presence(3, "sB")?;
    let expected = Presence::Here(Some(opened(won)));
    if withdrawn.is_some() || here != expected {
        return Err(format!(
            "after the loser's withdrawal the end shows {withdrawn:?} (none until the landing expected), and after the winner's landing holds the row {here:?} ({expected:?} expected)"
        ));
    }
    Ok(format!(
        "two live arrivals rendered in neither; account {loser} lost in the old room and withdrew, and the landing put the row in account {winner}'s arrival's epoch"
    ))
}

/// One input an end of `sB` takes: a frame from its author's account, or the row's landing, its
/// marks taking in the frames named and its epoch the arrival's.
enum Step {
    Frame(u8, Frame),
    Land(Vec<Frame>, Frame),
}

/// A world and the inputs its ends made.
type Built = dyn Fn() -> Result<(World, Vec<Step>), String>;

/// Every order of `steps`, each delivered to a fresh end `3` of `sB` from the world `world`
/// builds, answering the row's presence there after each order; one presence in every order
/// (`lean/Embedded/RoomStore.lean`, `presence_order_free`).
fn ordered(world: &Built) -> Result<(usize, BTreeMap<String, Vec<String>>), String> {
    let (_, steps) = world()?;
    let mut order: Vec<usize> = (0..steps.len()).collect();
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut count = 0;
    let mut failed = None;
    permute(&mut order, 0, &mut |order| {
        if failed.is_some() {
            return;
        }
        let taken = world().and_then(|(mut world, steps)| {
            for at in order {
                match steps.get(*at).ok_or("no step")? {
                    Step::Frame(from, frame) => world.carry(*from, 3, "sB", frame)?,
                    Step::Land(taken, epoch) => {
                        let taken: Vec<&Frame> = taken.iter().collect();
                        world.land(3, "sB", &taken, Some(epoch))?;
                    }
                }
            }
            world.presence(3, "sB")
        });
        match taken {
            Ok(presence) => {
                count += 1;
                seen.entry(format!("{presence:?}"))
                    .or_default()
                    .push(order.iter().map(ToString::to_string).collect());
            }
            Err(why) => failed = Some(why),
        }
    });
    if let Some(why) = failed {
        return Err(why);
    }
    Ok((count, seen))
}

fn permute(steps: &mut [usize], at: usize, each: &mut dyn FnMut(&[usize])) {
    if at == steps.len() {
        each(steps);
        return;
    }
    for next in at..steps.len() {
        steps.swap(at, next);
        permute(steps, at + 1, each);
        steps.swap(at, next);
    }
}

/// An arrival, a co-member's departure of its epoch, the arrival's withdrawal and the landing
/// stating the arrival's epoch, taken in each of their 24 orders, leave one presence, the one the
/// landing states: no co-member's undecided move moves the row; two epochs, each an arrival and its
/// departure, and the landing stating the second, leave one presence in all 120 orders (review
/// 1208's wmoved 1 and 3, 1208-b R1): no record of the decided moves exists for an order to split
/// (docs/spec/sync/peers.yaml, Departed).
fn orders() -> Result<String, String> {
    let three = || -> Result<(World, Vec<Step>), String> {
        let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 2, 3])]);
        let (departure, arrival) = world.moved(1, "sA", "sB", &["title"])?;
        world.carry(1, 2, "sB", &arrival)?;
        world.land(2, "sB", &[&arrival], Some(&arrival))?;
        let left = world
            .held(2, "sB")?
            .departure(TABLE, ROW)
            .expect("read room departure")
            .ok_or("account 2 holds the arrival in no epoch")?;
        let departed = world.frame(2, "sB", &[left])?;
        let signer = seed(1).ok_or("no seed")?;
        let withdrawal = world
            .stream(1, "sB")?
            .withdraw(&departure.header.digest, &mut |digest| {
                signer.roomed(digest)
            })
            .expect("withdraw room arrival")
            .ok_or("account 1 withdrew nothing")?;
        let landing = Step::Land(vec![arrival.clone()], arrival.clone());
        Ok((
            world,
            vec![
                Step::Frame(1, arrival),
                Step::Frame(2, departed),
                Step::Frame(1, withdrawal),
                landing,
            ],
        ))
    };
    let (orders, seen) = ordered(&three)?;
    let (world, steps) = three()?;
    drop(world);
    let landed = steps.iter().find_map(|step| match step {
        Step::Land(_, epoch) => Some(format!("{:?}", Presence::Here(Some(opened(epoch))))),
        Step::Frame(..) => None,
    });
    if seen.len() != 1 || seen.keys().next() != landed.as_ref() {
        return Err(format!(
            "an arrival, its departure, its withdrawal and its landing in {orders} orders leave {seen:?} ({landed:?} expected in every one)"
        ));
    }
    let four = || -> Result<(World, Vec<Step>), String> {
        let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 2, 3, 4]), ("sC", &[4])]);
        let (_, first) = world.moved(1, "sA", "sB", &["title"])?;
        world.carry(1, 2, "sB", &first)?;
        world.land(2, "sB", &[&first], Some(&first))?;
        let left = world
            .held(2, "sB")?
            .departure(TABLE, ROW)
            .expect("read room departure")
            .ok_or("account 2 holds the first arrival in no epoch")?;
        let departed = world.frame(2, "sB", &[left])?;
        let (_, second) = world.moved(4, "sC", "sB", &["title"])?;
        world.carry(4, 2, "sB", &second)?;
        world.land(2, "sB", &[&first, &departed, &second], Some(&second))?;
        let left = world
            .held(2, "sB")?
            .departure(TABLE, ROW)
            .expect("read room departure")
            .ok_or("account 2 holds the second arrival in no epoch")?;
        let again = world.frame(2, "sB", &[left])?;
        let landing = Step::Land(
            vec![first.clone(), departed.clone(), second.clone()],
            second.clone(),
        );
        Ok((
            world,
            vec![
                Step::Frame(1, first),
                Step::Frame(2, departed),
                Step::Frame(4, second),
                Step::Frame(2, again),
                landing,
            ],
        ))
    };
    let (epochs, seen_two) = ordered(&four)?;
    let (_, steps) = four()?;
    let landed_two = steps.iter().find_map(|step| match step {
        Step::Land(_, epoch) => Some(format!("{:?}", Presence::Here(Some(opened(epoch))))),
        Step::Frame(..) => None,
    });
    if seen_two.len() != 1 || seen_two.keys().next() != landed_two.as_ref() {
        return Err(format!(
            "two epochs each departed and the landing in {epochs} orders leave {seen_two:?} ({landed_two:?} expected in every one)"
        ));
    }
    Ok(format!(
        "{orders} orders leave one presence, the landed epoch's; two departed epochs and the landing leave one, the second's, in all {epochs} orders"
    ))
}

/// docs/spec/sync/peers.yaml, Departed
fn decided() -> Result<String, String> {
    let mut said = Vec::new();
    for named in ["commit", "R1"] {
        let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 2, 3, 4, 5]), ("sC", &[4])]);
        let (_, first) = world.moved(1, "sA", "sB", &["title"])?;
        world.carry(1, 2, "sB", &first)?;
        world.land(2, "sB", &[&first], Some(&first))?;
        let left = world
            .held(2, "sB")?
            .departure(TABLE, ROW)
            .map_err(|error| error.to_string())?
            .ok_or("account 2 holds the first arrival in no epoch")?;
        let departed = world.frame(2, "sB", &[left])?;
        let (_, second) = world.moved(4, "sC", "sB", &["title"])?;
        world.carry(4, 2, "sB", &second)?;
        world.land(2, "sB", &[&first, &departed, &second], Some(&second))?;
        let left = world
            .held(2, "sB")?
            .departure(TABLE, ROW)
            .map_err(|error| error.to_string())?
            .ok_or("account 2 holds the second arrival in no epoch")?;
        let again = world.frame(2, "sB", &[left])?;
        for (from, frame) in [(1, &first), (2, &departed), (4, &second), (2, &again)] {
            world.carry(from, 3, "sB", frame)?;
        }
        world.header(1, 5, "sB", &first)?;
        world.carry(2, 5, "sB", &departed)?;
        world.header(4, 5, "sB", &second)?;
        world.carry(2, 5, "sB", &again)?;
        let steps: [(&Frame, Option<&Frame>); 4] = if named == "commit" {
            [
                (&first, Some(&first)),
                (&departed, Some(&first)),
                (&second, Some(&second)),
                (&again, Some(&second)),
            ]
        } else {
            [
                (&departed, None),
                (&second, Some(&second)),
                (&first, Some(&first)),
                (&again, Some(&first)),
            ]
        };
        let mut taken: Vec<&Frame> = Vec::new();
        let mut last = None;
        for (frame, epoch) in steps {
            taken.push(frame);
            last = epoch;
            for end in [2, 3, 5] {
                world.land(end, "sB", &taken, epoch)?;
            }
        }
        let expected = Presence::Here(last.map(opened));
        let seen = [
            world.presence(2, "sB")?,
            world.presence(3, "sB")?,
            world.presence(5, "sB")?,
        ];
        if seen.iter().any(|presence| *presence != expected) {
            return Err(format!(
                "decided in the {named} order, the departer, the co-member and the late joiner hold the row {seen:?} ({expected:?}, the last landing's epoch, expected at each)"
            ));
        }
        said.push(format!(
            "{named}: account {}'s arrival",
            last.map_or(0, |frame| frame.header.author.account)
        ));
    }
    Ok(format!(
        "decided in the commit order and in D, A2, A1, D2, the departer, a co-member and a late joiner each stand in the last landing's epoch: {}",
        said.join(", ")
    ))
}

/// A device that holds a row's arrival as its signed header alone (it joined after the arrival
/// was decided) takes a co-member's write stated in the arrival's epoch; the row's landing then
/// decides that write there as at an end that held the arrival whole, and both render the row
/// alike (review 1208's wmoved 2).
fn late() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1]), ("sB", &[1, 2, 3])]);
    let (_, arrival) = world.moved(1, "sA", "sB", &["title"])?;
    world.carry(1, 2, "sB", &arrival)?;
    world.header(1, 3, "sB", &arrival)?;
    let written = world.frame(2, "sB", &[write("title")])?;
    world.carry(2, 3, "sB", &written)?;
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope("sB"), author(1), arrival.header.turn);
    marks.take(&scope("sB"), author(2), written.header.turn);
    let mut decided = Vec::new();
    for end in [2, 3] {
        let stream = world.stream(end, "sB")?;
        let unit = (
            String::new(),
            marks.clone(),
            Vec::new(),
            Some(Epoch {
                author: arrival.header.author,
                turn: arrival.header.turn,
                digest: arrival.header.digest,
            }),
        );
        drop(
            stream
                .land(&[(TABLE, ROW, std::slice::from_ref(&unit))])
                .map_err(|error| error.to_string())?,
        );
        let pruned = stream
            .room(|room| !room.bodied(author(2), written.header.turn))
            .unwrap_or_default();
        decided.push(pruned);
    }
    let shown = [
        world.standing(2, "sB", "title")?,
        world.standing(3, "sB", "title")?,
    ];
    if decided != [true, true] || shown[0] != shown[1] {
        return Err(format!(
            "the landing decided account 2's write at the whole end {}, at the late end {}; the title stands {:?} and {:?}",
            decided[0], decided[1], shown[0], shown[1]
        ));
    }
    Ok("the landing decided the write stated in an epoch the late end never held, and both ends render the row alike".to_owned())
}

/// An end that loses a row's disclosure holds that row's undecided frames until a signed fact
/// decides them (`arch/rooms-minimal.md`, residuals): account 2 edits the row in the old room,
/// account 1 moves it out, and account 3, a member of the old room alone, takes both; the row is
/// withheld there, so no answer lands it at 3 again, and its marks never decide either frame. Only
/// account 2's verdict of its edit lets the edit go; the departure stays held.
fn withheld() -> Result<String, String> {
    let mut world = World::new(&[("sA", &[1, 2, 3]), ("sB", &[1])]);
    let edit = world.frame(2, "sA", &[write("title")])?;
    let (departure, _) = world.moved(1, "sA", "sB", &["title"])?;
    world.carry(2, 3, "sA", &edit)?;
    world.carry(1, 3, "sA", &departure)?;
    let held = world.presence(3, "sA")?;
    if held != Presence::Here(None) {
        return Err(format!(
            "the old room's end holds the departed row {held:?} before any landing (Here(None) expected: the move is its author's word)"
        ));
    }
    let live = |world: &mut World, frame: &Frame| -> Result<bool, String> {
        let stream = world.stream(3, "sA")?;
        drop(
            stream
                .order(|room, _| room.prune(&mut |_, _| {}))
                .expect("room event"),
        );
        Ok(stream
            .order(|room, _| room.live(frame.header.author, frame.header.turn))
            .expect("read room live frame")
            .0)
    };
    let held = [live(&mut world, &edit)?, live(&mut world, &departure)?];
    if held != [true, true] {
        return Err(format!(
            "with no landing the withheld row's edit stays {} and its departure {}: something but a signed fact decided them",
            held[0], held[1]
        ));
    }
    world.reject(2, 3, "sA", &edit)?;
    let after = [live(&mut world, &edit)?, live(&mut world, &departure)?];
    if after != [false, true] {
        return Err(format!(
            "after account 2's verdict the edit stays {} and the departure {}",
            after[0], after[1]
        ));
    }
    Ok("confirmed: the withheld row's edit and departure stay held undecided with no landing; account 2's verdict let the edit go, the departure stays until a signed fact decides it".to_owned())
}

/// A record committing the row into `room` with its sealed field `pay` holding `envelope`, as the
/// device's run leaves it: the move's swap staged over the envelope the run met.
fn sealed_push(counter: u64, room: &str, envelope: &[u8]) -> Push {
    let mut record = push(counter, room);
    if let Some(Image::Value {
        value: Value::Object(object),
        ..
    }) = record.after_images.first_mut()
    {
        object.insert("pay", Value::Bytes(envelope.to_vec()));
    }
    record
}

/// Whether `bytes` hold `envelope` anywhere.
fn carries(bytes: &[u8], envelope: &[u8]) -> bool {
    bytes
        .windows(envelope.len())
        .any(|window| window == envelope)
}

/// The room half of a sealed move (Departed; fields/sealed.yaml, Audience): the mover's run swapped
/// the row's envelope for one sealed again to `sB`, so the arrival carries that envelope and no
/// byte of the one sealed to `sA`, the departure carries neither, `sB`'s end shows the swapped
/// envelope and `sA`'s withholds the row. The device's sealing again and the deployment's swap are
/// judged end to end by `bench-core scale paired` (`relocated`).
fn sealed() -> Result<String, String> {
    let met = [0xa5; 48];
    let swapped = [0x5b; 48];
    let mut world = World::new(&[("sA", &[1, 2]), ("sB", &[1, 3])]);
    let first = commit(&mut world, 1, &sealed_push(1, "sA", &met))?;
    let inserted = first
        .iter()
        .find(|(room, _)| room == "sA")
        .map(|(_, frame)| frame.clone())
        .ok_or("no frame of sA")?;
    world.carry(1, 2, "sA", &inserted)?;
    let moved = commit(&mut world, 1, &sealed_push(2, "sB", &swapped))?;
    let framed = |room: &str| {
        moved
            .iter()
            .find(|(named, _)| named == room)
            .map(|(_, frame)| frame.clone())
            .ok_or_else(|| format!("the move framed nothing into {room}"))
    };
    let (departure, arrival) = (framed("sA")?, framed("sB")?);
    let wire = |world: &mut World, room: &str, frame: &Frame| -> Result<Vec<u8>, String> {
        let writes = world
            .stream(1, room)?
            .spell(frame)
            .expect("spell room frame");
        let message = Message::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: Some(writes),
        };
        Ok(world.stream(1, room)?.encode(&message))
    };
    let (left, arrived) = (
        wire(&mut world, "sA", &departure)?,
        wire(&mut world, "sB", &arrival)?,
    );
    let carried = [
        carries(&left, &met),
        carries(&left, &swapped),
        carries(&arrived, &met),
        carries(&arrived, &swapped),
    ];
    if carried != [false, false, false, true] {
        return Err(format!(
            "the departure carries the envelope met {}, the one sealed again {}; the arrival carries the envelope met {}, the one sealed again {} (only the arrival's sealed-again one expected)",
            carried[0], carried[1], carried[2], carried[3]
        ));
    }
    world.carry(1, 3, "sB", &arrival)?;
    world.carry(1, 2, "sA", &departure)?;
    let shown = world
        .stream(3, "sB")?
        .shown(
            &std::iter::once((TABLE.to_owned(), ROW.to_owned())).collect(),
            &|_, _| false,
        )
        .map_err(|error| error.to_string())?
        .into_iter()
        .flat_map(|(_, _, cells)| cells)
        .find(|(field, _)| field == "pay")
        .map(|(_, shown)| shown);
    let held = world.presence(2, "sA")?;
    let mine = world.presence(1, "sA")?;
    world.land(3, "sB", &[], Some(&arrival))?;
    let landed = world
        .stream(3, "sB")?
        .shown(
            &std::iter::once((TABLE.to_owned(), ROW.to_owned())).collect(),
            &|_, _| false,
        )
        .map_err(|error| error.to_string())?
        .into_iter()
        .flat_map(|(_, _, cells)| cells)
        .find(|(field, _)| field == "pay")
        .map(|(_, shown)| shown);
    if shown.as_ref().is_some_and(|shown| *shown != Shown::Landed)
        || landed != Some(Shown::Value(Some(Value::Bytes(swapped.to_vec()))))
        || held != Presence::Here(None)
        || mine != Presence::Departed
    {
        return Err(format!(
            "sB's end shows pay {shown:?} before the landing (nothing of the arrival expected), {landed:?} once it states the arrival's epoch (the envelope sealed again expected); sA's co-member end holds the row {held:?} (Here(None) until a landing expected), the mover {mine:?} (Departed expected)"
        ));
    }
    Ok(format!(
        "the arrival ({} B) carried the envelope sealed again to sB and no byte of the one sealed to sA; the departure ({} B) carried neither; sB's end showed nothing of it until the landing stated its epoch, then the swapped envelope; the mover withholds the row in sA, its co-member until a landing",
        arrived.len(),
        left.len()
    ))
}

/// Every seed.
pub(super) fn run() -> bool {
    let mut green = true;
    let seeds = [
        ("committed", committed()),
        ("departed", departed()),
        ("edited", edited()),
        ("epoch", epoch()),
        ("concurrent", concurrent()),
        ("sealed", sealed()),
        ("orders", orders()),
        ("late", late()),
        ("decided", decided()),
        ("withheld", withheld()),
    ];
    for (name, outcome) in seeds {
        match outcome {
            Ok(said) => println!("rooms moves {name}: green, {said}"),
            Err(why) => {
                println!("rooms moves {name}: RED {why}");
                green = false;
            }
        }
    }
    green
}
