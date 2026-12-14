//! Frames an honest end never writes, taken by one device's room (docs/spec/sync/peers.yaml,
//! Checked, Ranked): a reference at the greatest depth, sums at the `i64` limits in two arrival
//! orders, a convicted author never named as `top`, and the work of repeated proofs and of a log's
//! growth over frames that never place, and of a render over resets the record floor absorbs at
//! another cell or over a record of many writes, each as a 1x/10x row. `twin rooms hostile`.

use remote::link::room::Resolve;
use std::sync::atomic::Ordering;

use remote::link::room::{Motion, Named, Stream};
use sequence::room::{Author, Era, Header, Marks, Reference, Scope};
use storage::room::{CellKey, Composed, Effect, Frame, Signed, Taken, WORK, Write};
use value::{Hex, Writer};

const WALKED: usize = 4;
const FLOORED: usize = 8;
const CONVICTED: usize = 6;
const SCANNED: usize = 7;

const fn author(account: u32, device: u32) -> Author {
    Author { account, device }
}

fn header(by: Author, turn: u32, references: Vec<Reference>, digest: u8) -> Header {
    Header {
        author: by,
        turn,
        anchor: 0,
        log: [0; 32],
        era: Era::default(),
        body: [0; 32],
        writer: [0; 17],
        counter: 0,
        chain: [0; 32],
        deletes: Vec::new(),
        references,
        digest: [digest; 32],
    }
}

/// One device's room order, held in a store of its own and driven through its stream's events.
struct Room(Stream);

impl Room {
    fn new(me: Author) -> Self {
        Self(Stream::new(
            (
                super::memory(),
                remote::link::room::Scope::Audience {
                    audience: "s1".to_owned(),
                },
            ),
            [0; 32],
            [0; 32],
            me,
            &[0; 32],
            &[],
            (
                std::collections::BTreeMap::new(),
                std::rc::Rc::new(
                    |_: &Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false),
                ),
            ),
        ))
    }

    /// The key of the world's cell `cell` of the fold unit `unit`: the field `c<cell>` of the row
    /// `u<unit>`.
    fn key(&mut self, unit: u32, cell: u32) -> CellKey {
        let named = Named {
            table: "t".to_owned(),
            row: format!("u{unit}"),
            field: format!("c{cell}"),
            own: false,
            effect: Effect::Reset,
            epoch: None,
            motion: Motion::Stay,
            value: None,
        };
        self.0
            .number(&[named])
            .expect("number frame")
            .into_iter()
            .next()
            .map_or_else(CellKey::low, |write| write.cell)
    }

    fn write(&mut self, unit: u32, cell: u32, effect: Effect) -> Write {
        Write {
            cell: self.key(unit, cell),
            effect,
            spelling: Signed::Filed,
        }
    }

    fn take(&mut self, frame: &Frame) -> Taken {
        self.0
            .order(|room, landings| room.take(frame, landings))
            .expect("take frame")
            .0
    }

    fn compose(
        &mut self,
        writes: &mut dyn FnMut(&Header) -> Composed,
        sign: &mut storage::room::Sign<'_>,
    ) -> Option<Frame> {
        self.0
            .order(|room, landings| {
                room.compose(writes, [0; 32], ([0; 17], 0), Vec::new(), (sign, landings))
            })
            .expect("compose frame")
            .0
            .into()
    }

    fn render(&self, cell: &CellKey) -> storage::room::Rendered {
        self.0.room(|room| room.render(cell)).unwrap_or_default()
    }
}

fn work(at: usize) -> u64 {
    WORK.get(at)
        .map_or(0, |counter| counter.load(Ordering::Relaxed))
}

fn depth() -> Result<(), String> {
    let named = Reference {
        author: author(2, 1),
        turn: 0,
        digest: [7; 32],
        era: Era::default(),
        depth: u64::MAX,
    };
    let frame = Frame {
        motions: Vec::new(),
        values: Vec::new(),
        header: header(author(1, 1), 0, vec![named], 1),
        signature: [0; 64],
        writes: Vec::new(),
    };
    match Room::new(author(3, 1)).take(&frame) {
        Taken::Convicted => Ok(()),
        taken => Err(format!(
            "a reference at depth u64::MAX is {taken:?}, not Convicted"
        )),
    }
}

fn sums() -> Result<(), String> {
    let frame = |account: u32, amount: i64, cell: &CellKey| Frame {
        motions: Vec::new(),
        values: Vec::new(),
        header: header(
            author(account, 1),
            0,
            Vec::new(),
            u8::try_from(account).unwrap_or(0),
        ),
        signature: [0; 64],
        writes: vec![Write {
            cell: cell.clone(),
            effect: Effect::Sum(amount),
            spelling: Signed::Filed,
        }],
    };
    let mut shown = Vec::new();
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
        let mut room = Room::new(author(9, 1));
        let cell = room.key(0, 0);
        let frames = [
            frame(1, i64::MAX, &cell),
            frame(2, 1, &cell),
            frame(3, -1, &cell),
        ];
        for at in order {
            if let Some(frame) = frames.get(at) {
                room.take(frame);
            }
        }
        shown.push(room.render(&cell).sum);
    }
    if shown.iter().all(|sum| *sum == i64::MAX) {
        Ok(())
    } else {
        Err(format!(
            "i64::MAX, 1 and -1 render {shown:?} by arrival order, not one i64::MAX"
        ))
    }
}

fn tops() -> Result<(), String> {
    let mut room = Room::new(author(3, 1));
    let honest = header(author(2, 1), 0, Vec::new(), 2);
    let convicted = header(author(1, 1), 0, Vec::new(), 1);
    for header in [&convicted, &honest] {
        room.take(&Frame {
            motions: Vec::new(),
            values: Vec::new(),
            header: header.clone(),
            signature: [0; 64],
            writes: Vec::new(),
        });
    }
    let proof = Header {
        digest: [9; 32],
        ..convicted
    };
    if room.take(&Frame {
        motions: Vec::new(),
        values: Vec::new(),
        header: proof,
        signature: [0; 64],
        writes: Vec::new(),
    }) != Taken::Convicted
    {
        return Err("an equivocation is not Convicted".to_owned());
    }
    let frame = room
        .compose(&mut |_| (Vec::new(), Vec::new(), Vec::new()), &mut |_| {
            ([5; 32], [0; 64])
        })
        .ok_or("the room composed no frame")?;
    let named: Vec<Author> = frame
        .header
        .references
        .iter()
        .map(|reference| reference.author)
        .collect();
    if named == [honest.author] {
        Ok(())
    } else {
        Err(format!(
            "a write names {named:?}, not the honest author alone"
        ))
    }
}

/// One author's `size` chained frames taken, each with an undecided write, so the room holds
/// them (a frame every write of which is decided goes in the event that decides it), then one
/// equivocation at each turn from the first: the frames the convictions visited, and the proofs.
fn repeated(size: u32) -> Result<(u64, u64), String> {
    let by = author(1, 1);
    let mut source = Room::new(by);
    let write = source.write(0, 0, Effect::Reset);
    let mut next = 0u32;
    let frames: Vec<Frame> = (0..size)
        .filter_map(|_| {
            source.compose(
                &mut |_| (vec![write.clone()], Vec::new(), vec![None]),
                &mut |_| {
                    next += 1;
                    let mut digest = [0; 32];
                    digest[..4].copy_from_slice(&next.to_le_bytes());
                    (digest, [0; 64])
                },
            )
        })
        .collect();
    let mut room = Room::new(author(9, 1));
    room.write(0, 0, Effect::Reset);
    for frame in &frames {
        room.take(frame);
    }
    let before = work(CONVICTED);
    for frame in &frames {
        let mut header = frame.header.clone();
        header.digest[31] ^= 1;
        let taken = room.take(&Frame {
            motions: Vec::new(),
            values: Vec::new(),
            header,
            signature: [0; 64],
            writes: Vec::new(),
        });
        if taken != Taken::Convicted {
            return Err(format!("an equivocation is {taken:?}"));
        }
    }
    Ok((work(CONVICTED) - before, u64::from(size)))
}

/// `size` frames anchored past the first root's end once the audience succeeded, refused in the
/// event that takes each (docs/spec/sync/peers.yaml, Room: the prune that refuses them runs in it),
/// then `extends` log entries: the waiting frames the growth visited, and the frames still
/// waiting.
fn stuck(size: u32) -> Result<(u64, usize), String> {
    let mut room = Room::new(author(9, 1));
    drop(
        room.0
            .order(|room, landings| room.succeed([5; 32], landings))
            .map_err(|error| error.to_string())?,
    );
    for account in 1..=size {
        let mut stuck = header(author(account, 1), 0, Vec::new(), 1);
        stuck.anchor = 1;
        if room.take(&Frame {
            motions: Vec::new(),
            values: Vec::new(),
            header: stuck,
            signature: [0; 64],
            writes: Vec::new(),
        }) != Taken::Waits
        {
            return Err("a frame anchored past its root does not wait".to_owned());
        }
    }
    let mut live = header(author(size + 1, 1), 0, Vec::new(), 1);
    live.era = Era {
        successions: 1,
        removals: 0,
    };
    live.anchor = 1;
    live.log = [6; 32];
    room.take(&Frame {
        motions: Vec::new(),
        values: Vec::new(),
        header: live,
        signature: [0; 64],
        writes: Vec::new(),
    });
    let before = work(SCANNED);
    for at in 0..8u8 {
        let era = Era {
            successions: 1,
            removals: 0,
        };
        drop(
            room.0
                .order(|room, landings| room.extend(era, [6 + at; 32], landings))
                .map_err(|error| error.to_string())?,
        );
    }
    let waits = room.0.room(storage::room::Room::waits).unwrap_or_default();
    Ok((work(SCANNED) - before, waits))
}

fn repeats() -> Result<(), String> {
    let (small, large) = (50, 500);
    let ((a, _), (b, _)) = (repeated(small)?, repeated(large)?);
    println!(
        "rooms hostile repeated proofs: {a} frame(s) visited at {small} proofs, {b} at {large}"
    );
    if b * u64::from(small) > 2 * a * u64::from(large) {
        return Err(format!(
            "repeated proofs visit {a} frames at {small} and {b} at {large}, growing past 2x per proof"
        ));
    }
    Ok(())
}

fn waiting() -> Result<(), String> {
    let (small, large) = (50, 500);
    let ((a, held), (b, held_large)) = (stuck(small)?, stuck(large)?);
    println!("rooms hostile stuck frames: {a} visit(s) at {small} waiting, {b} at {large}");
    if held != 0 || held_large != 0 {
        return Err(format!(
            "{held} and {held_large} frames wait at {small} and {large}, not 0: a frame past a succeeded root is refused in the event that takes it"
        ));
    }
    if b > 2 * a + 8 {
        return Err(format!(
            "log growth visits {a} waiting frames at {small} and {b} at {large}, past 2x"
        ));
    }
    Ok(())
}

/// `size` records, each resetting cell 0 (unit 0) and cell 1 (unit 1), then unit 1's answer
/// whose source at cell 1 outranks them all, so the record floor absorbs every one: the placed
/// writes a render of cell 0 walked, a render.
fn buried(size: u32) -> (u64, u64) {
    let mut room = Room::new(author(9, 1));
    let writes = vec![
        room.write(0, 0, Effect::Reset),
        room.write(1, 1, Effect::Reset),
    ];
    let (zero, one) = (room.key(0, 0), room.key(1, 1));
    for account in 1..=size {
        room.take(&Frame {
            motions: Vec::new(),
            values: Vec::new(),
            header: header(author(account, 1), 0, Vec::new(), 1),
            signature: [0; 64],
            writes: writes.clone(),
        });
    }
    let source = Reference {
        author: author(size + 1, 1),
        turn: 0,
        digest: [3; 32],
        era: Era::default(),
        depth: 2,
    };
    let floored = work(FLOORED);
    let unit = one.unit.clone();
    drop(
        room.0
            .order(|room, _| room.land(&unit, &[(one, Some((source, 0)))], Marks::default()))
            .expect("room event"),
    );
    let floored = work(FLOORED) - floored;
    let before = work(WALKED);
    for _ in 0..10 {
        std::hint::black_box(room.render(&zero));
    }
    ((work(WALKED) - before) / 10, floored)
}

/// One record resetting cell 0 (unit 0) and `size` cells of unit 1, none absorbed: the placed
/// writes a render of cell 0 walked or looked at, a render.
fn wide(size: u32) -> u64 {
    let mut room = Room::new(author(9, 1));
    let zero = room.key(0, 0);
    let mut writes = vec![room.write(0, 0, Effect::Reset)];
    writes.extend((1..=size).map(|cell| room.write(1, cell, Effect::Reset)));
    room.take(&Frame {
        motions: Vec::new(),
        values: Vec::new(),
        header: header(author(1, 1), 0, Vec::new(), 1),
        signature: [0; 64],
        writes,
    });
    let before = work(WALKED);
    for _ in 0..10 {
        std::hint::black_box(room.render(&zero));
    }
    (work(WALKED) - before) / 10
}

fn absorbed() -> Result<(), String> {
    let (small, large) = (50, 500);
    let ((a, landed_a), (b, landed_b)) = (buried(small), buried(large));
    println!(
        "rooms hostile absorbed elsewhere: {a} write(s) walked a render at {small} absorbed records, {b} at {large}; the landing that absorbed them crossed {landed_a} and {landed_b} resets"
    );
    if b > 2 * a + 2 {
        return Err(format!(
            "a render walks {a} absorbed resets at {small} and {b} at {large}, past 2x"
        ));
    }
    Ok(())
}

fn scanned() -> Result<(), String> {
    let (small, large) = (50, 500);
    let (a, b) = (wide(small), wide(large));
    println!(
        "rooms hostile wide record: {a} write(s) walked a render at {small} cells, {b} at {large}"
    );
    if b > 2 * a + 2 {
        return Err(format!(
            "a render looks at {a} writes of a {small}-cell record and {b} of a {large}-cell one, past 2x"
        ));
    }
    Ok(())
}

fn hello() -> Result<(), String> {
    let mut room = Room::new(author(9, 1));
    for (account, digest) in [(1, 1), (2, 2)] {
        let frame = Frame {
            motions: Vec::new(),
            values: Vec::new(),
            header: header(author(account, 1), 0, Vec::new(), digest),
            signature: [0; 64],
            writes: Vec::new(),
        };
        if room.take(&frame) != Taken::Placed {
            return Err("an honest frame was not placed".to_owned());
        }
    }
    drop(
        room.0
            .order(|room, _| room.remove(2))
            .map_err(|error| error.to_string())?,
    );
    let vector = room.0.room(storage::room::Room::vector).unwrap_or_default();
    if vector != [(author(1, 1), 1)] {
        return Err(format!(
            "the hello vector after the Remove of account 2 is {vector:?}, not account 1's entry alone"
        ));
    }
    Ok(())
}

pub(super) fn run() -> bool {
    let mut green = true;
    for (name, outcome) in [
        ("depth", depth()),
        ("sums", sums()),
        ("tops", tops()),
        ("repeats", repeats()),
        ("waiting", waiting()),
        ("absorbed", absorbed()),
        ("scanned", scanned()),
        ("hello", hello()),
    ] {
        println!(
            "rooms hostile {name}: {}",
            outcome
                .as_ref()
                .map_or_else(|why| format!("RED {why}"), |()| "green".to_owned())
        );
        green &= outcome.is_ok();
    }
    green
}

/// The parity lines the TypeScript port decides again: a header whose reference is at the
/// greatest depth, and marks taken at the greatest turn.
pub(super) fn parity() -> Vec<String> {
    let named = Reference {
        author: author(2, 1),
        turn: 0,
        digest: [7; 32],
        era: Era::default(),
        depth: u64::MAX,
    };
    let header = header(author(1, 1), 0, vec![named], 1);
    let mut bytes = Writer::new();
    header.encode(&mut bytes);
    let ranks: Vec<String> = (0..3)
        .map(|op| {
            let rank = header.rank(op);
            format!(
                "[{},{},\"{}\",{},{},{},{}]",
                rank.era.successions,
                rank.era.removals,
                rank.depth,
                rank.author.account,
                rank.author.device,
                rank.turn,
                rank.op
            )
        })
        .collect();
    let mut lines = vec![format!(
        "{{\"header\":\"{}\",\"digest\":\"{}\",\"depth\":\"{}\",\"malformed\":{},\"ranks\":[{}]}}",
        Hex::encode(&bytes.finish()),
        Hex::encode(&header.digest),
        header.depth(),
        header.malformed(),
        ranks.join(",")
    )];
    let audience = |audience: &str| Scope::Audience {
        audience: audience.to_owned(),
    };
    let takes = [
        (audience("s1"), author(1, 1), u32::MAX),
        (audience("s1"), author(1, 2), 0),
        (audience("s2"), author(1, 1), 3),
        (Scope::Account { root: [5; 32] }, author(1, 2), 1),
    ];
    let mut marks = Marks::default();
    for (scope, by, turn) in &takes {
        marks.take(scope, *by, *turn);
    }
    let mut out = Writer::new();
    marks.encode(&mut out);
    let spelled: Vec<String> = takes
        .iter()
        .map(|(scope, by, turn)| {
            format!(
                "[\"{}\",{},{},{turn}]",
                super::spelled(scope),
                by.account,
                by.device
            )
        })
        .collect();
    let asks: Vec<String> = takes
        .iter()
        .flat_map(|(_, by, turn)| [turn.saturating_sub(1), *turn].map(|at| (*by, at)))
        .flat_map(|(by, at)| takes.iter().map(move |(scope, ..)| (scope, by, at)))
        .map(|(scope, by, at)| {
            format!(
                "[\"{}\",{},{},{at},{}]",
                super::spelled(scope),
                by.account,
                by.device,
                marks.decides(scope, by, at)
            )
        })
        .collect();
    lines.push(format!(
        "{{\"takes\":[{}],\"marks\":\"{}\",\"asks\":[{}]}}",
        spelled.join(","),
        Hex::encode(&out.finish()),
        asks.join(",")
    ));
    lines
}
