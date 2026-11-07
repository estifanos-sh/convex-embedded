//! How many log rows a fold's rebuild replays on the paths a device walks between two operations
//! of one field (docs/spec/storage/fields/cost.md, Resident), each count at `n` and `10n`.

use std::path::Path;

use sequence::fold::{Fold, Frontier, Row, PENDING};
use sequence::{Kind, Writer};
use storage::{Tail, Value};
use value::Object;

use super::fielded::{failed, text, typed, Landed, Log};
use super::fold::{Device, Sent, BODY, NOTES};
use crate::HEAP;

type Failed = storage::StorageError;

const TITLE: &str = "title";
const CHARS: usize = 64;

fn replayed(device: &Device) -> u64 {
    device.store.fields().replayed()
}

fn body(value: &Value) -> Result<String, Failed> {
    match value {
        Value::String(text) => Ok(text.clone()),
        _ => Err(failed("a body that is no text")),
    }
}

fn keystroke(landed: &mut Landed) -> Result<Sent, Failed> {
    let held = landed.read()?.ok_or_else(|| failed("no body is held"))?;
    let text = body(&held)?;
    let at = text.len() / 2;
    landed.write(BODY, Value::String(typed(&text, at)))
}

fn plain(device: &mut Device) -> Result<Sent, Failed> {
    let mut patch = Object::new();
    patch.insert(TITLE, Value::Float64(1.0));
    device.put(patch)
}

fn between(dir: &Path, n: usize) -> Result<u64, Failed> {
    let mut device = Device::open_on(dir, &format!("stays-between-{n}"), NOTES, BODY)?;
    let edit = text();
    let mut value = (edit.start)(CHARS);
    let mut write = |device: &mut Device, at: usize| {
        (edit.next)(&mut value, at);
        let mut patch = Object::new();
        patch.insert(BODY, value.clone());
        device.put(patch)
    };
    for at in 0..n {
        write(&mut device, at)?;
    }
    let before = replayed(&device);
    plain(&mut device)?;
    write(&mut device, n)?;
    Ok(replayed(&device) - before)
}

fn answered(dir: &Path, n: usize) -> Result<u64, Failed> {
    let label = format!("stays-answered-{n}");
    let start = Value::String("a".repeat(CHARS));
    let mut landed = Landed::open(dir, &label, (NOTES, BODY, Kind::Text), start)?;
    for _ in 0..n {
        let sent = keystroke(&mut landed)?;
        landed.landed(&sent)?;
    }
    let before = replayed(&landed.device);
    let sent = keystroke(&mut landed)?;
    let between = plain(&mut landed.device)?;
    landed.device.merged(&sent)?;
    landed.device.merged(&between)?;
    keystroke(&mut landed)?;
    Ok(replayed(&landed.device) - before)
}

struct Followed {
    device: Device,
    logs: Vec<(String, Log, String)>,
}

impl Followed {
    fn open(dir: &Path, label: &str, k: usize, grant: bool, read: bool) -> Result<Self, Failed> {
        let mut device = Device::open_on(dir, label, NOTES, BODY)?;
        let mut logs = Vec::with_capacity(k);
        for at in 0..k {
            let text = "a".repeat(CHARS);
            let mut patch = Object::new();
            patch.insert(BODY, Value::String(text.clone()));
            if at > 0 {
                device.beside(at)?;
            }
            let sent = device.put(patch)?;
            device.merged(&sent)?;
            let mut log = Log::new(Kind::Text);
            let row = log.own(&sent)?;
            let id = device.id().to_owned();
            if grant {
                let (table, row, field) = device.place();
                device
                    .store
                    .fields()
                    .grant_all(&[(table, row, field, "cap".to_owned(), 0)])?;
            }
            if read {
                device.store.fields().reading(&[device.place()])?;
            }
            let tail = log.tail(&[&row]);
            device.store.fields().feed(&device.place(), &tail, None)?;
            logs.push((id, log, text));
        }
        Ok(Self { device, logs })
    }

    fn read(&mut self, at: usize) -> Result<(), Failed> {
        let Some((id, _, _)) = self.logs.get(at) else {
            return Err(failed("no such field"));
        };
        let id = id.clone();
        self.device.select(&id);
        let place = self.device.place();
        self.device.store.fields().reading(&[place])
    }

    fn feed(&mut self, at: usize, rows: &[&Row]) -> Result<(), Failed> {
        let Some((id, log, _)) = self.logs.get_mut(at) else {
            return Err(failed("no such field"));
        };
        self.device.select(id);
        let tail: Tail = log.tail(rows);
        self.device
            .store
            .fields()
            .feed(&self.device.place(), &tail, None)
            .map(drop)
    }

    fn theirs(&mut self, at: usize) -> Result<(), Failed> {
        let Some((_, log, text)) = self.logs.get_mut(at) else {
            return Err(failed("no such field"));
        };
        *text = typed(text, CHARS / 2);
        let row = log.theirs(&Value::String(text.clone()))?;
        self.feed(at, &[&row])
    }

    fn own(&mut self, at: usize) -> Result<Sent, Failed> {
        let Some((id, _, text)) = self.logs.get_mut(at) else {
            return Err(failed("no such field"));
        };
        *text = typed(text, CHARS / 2);
        let mut patch = Object::new();
        patch.insert(BODY, Value::String(text.clone()));
        self.device.select(id);
        self.device.put(patch)
    }

    fn landed(&mut self, at: usize, sent: &Sent) -> Result<(), Failed> {
        self.device.merged(sent)?;
        let Some((_, log, _)) = self.logs.get_mut(at) else {
            return Err(failed("no such field"));
        };
        let row = log.own(sent)?;
        self.feed(at, &[&row])
    }
}

fn passive(dir: &Path, n: usize) -> Result<u64, Failed> {
    let mut followed = Followed::open(dir, &format!("stays-passive-{n}"), 2, true, true)?;
    let before = replayed(&followed.device);
    for at in 0..n {
        followed.theirs(at % 2)?;
    }
    Ok(replayed(&followed.device) - before)
}

fn typist(dir: &Path, n: usize) -> Result<u64, Failed> {
    let mut followed = Followed::open(dir, &format!("stays-typist-{n}"), 2, true, true)?;
    let before = replayed(&followed.device);
    for _ in 0..n {
        let sent = followed.own(0)?;
        followed.theirs(1)?;
        followed.landed(0, &sent)?;
        followed.theirs(1)?;
    }
    Ok(replayed(&followed.device) - before)
}

fn alternating(dir: &Path, n: usize) -> Result<(u64, u64), Failed> {
    let mut followed = Followed::open(dir, &format!("stays-refused-{n}"), 2, false, false)?;
    let mut sent = Vec::with_capacity(n);
    for at in 0..n {
        sent.push((at % 2, followed.own(at % 2)?));
    }
    let before = replayed(&followed.device);
    for (at, one) in &sent {
        let id = followed
            .logs
            .get(*at)
            .map(|(id, _, _)| id.clone())
            .ok_or_else(|| failed("no such field"))?;
        followed.device.select(&id);
        followed.device.rejected(one)?;
    }
    Ok((
        replayed(&followed.device) - before,
        followed.device.store.fields().resident() as u64,
    ))
}

fn reclaimed(dir: &Path, n: usize) -> Result<(u64, u64, u64), Failed> {
    let mut followed = Followed::open(dir, &format!("stays-reclaimed-{n}"), 1, true, true)?;
    let mut sent = Vec::with_capacity(n);
    for _ in 0..n {
        sent.push(followed.own(0)?);
    }
    let fields = |followed: &Followed| {
        let fields = followed.device.store.fields();
        (fields.replayed(), fields.rendered())
    };
    let before = fields(&followed);
    let (usage, answered) = HEAP.measure(|| {
        for one in &sent {
            followed.device.reclaimed(one)?;
        }
        Ok::<_, Failed>(())
    });
    answered?;
    let after = fields(&followed);
    Ok((after.0 - before.0, after.1 - before.1, usage.blocks))
}

fn held(dir: &Path, k: usize) -> Result<(u64, u64, u64), Failed> {
    let (usage, opened) = HEAP.measure(|| {
        let mut followed = Followed::open(dir, &format!("stays-held-{k}"), k, true, true)?;
        for at in 0..k {
            followed.theirs(at)?;
        }
        Ok::<_, Failed>(followed)
    });
    let mut followed = opened?;
    let resident = followed.device.store.fields().resident() as u64;
    for at in 0..k {
        let id = followed
            .logs
            .get(at)
            .map(|(id, _, _)| id.clone())
            .ok_or_else(|| failed("no such field"))?;
        followed.device.select(&id);
        let place = followed.device.place();
        followed.device.store.fields().ungrant(&place)?;
    }
    let left = followed.device.store.fields().resident() as u64;
    Ok((resident, left, usage.live.max(0).cast_unsigned()))
}

#[derive(Clone, Copy)]
enum Leaving {
    Landed,
    Typed,
    Never,
}

/// docs/spec/storage/fields/cost.md, Resident
fn left(dir: &Path, k: usize, leaving: Leaving) -> Result<(u64, u64), Failed> {
    let label = format!("stays-left-{k}-{}", leaving as u8);
    let mut followed = Followed::open(dir, &label, k, true, false)?;
    let mut most = 0;
    let unfollow = |followed: &Followed| {
        let place = followed.device.place();
        followed.device.store.fields().unfollowed(&place)
    };
    for at in 0..k {
        if !matches!(leaving, Leaving::Never) {
            followed.read(at)?;
        }
        let sent = followed.own(at)?;
        most = most.max(followed.device.store.fields().resident());
        if matches!(leaving, Leaving::Typed) {
            unfollow(&followed)?;
        }
        followed.landed(at, &sent)?;
        most = most.max(followed.device.store.fields().resident());
        if matches!(leaving, Leaving::Landed) {
            unfollow(&followed)?;
        }
        most = most.max(followed.device.store.fields().resident());
    }
    let resident = followed.device.store.fields().resident();
    Ok((most as u64, resident as u64))
}

fn accepted(dir: &Path, k: usize) -> Result<u64, Failed> {
    let mut followed = Followed::open(dir, &format!("stays-accepted-{k}"), k, false, false)?;
    let mut sent = Vec::with_capacity(k);
    for at in 0..k {
        sent.push(followed.own(at)?);
    }
    for one in &sent {
        followed.device.merged(one)?;
    }
    Ok(followed.device.store.fields().resident() as u64)
}

fn writers() -> (Writer, Writer, Writer) {
    (
        Writer([1; sequence::WRITER]),
        Writer([2; sequence::WRITER]),
        Writer([3; sequence::WRITER]),
    )
}

fn pending(
    writer: Writer,
    model: &mut Fold,
    counter: u64,
    frontier: Frontier,
) -> Result<Row, Failed> {
    let held = match model.value(None).map_err(failed)? {
        Value::Float64(held) => held,
        _ => 0.0,
    };
    let ops = model
        .write(
            None,
            (&writer, counter),
            (&writer, counter << 24),
            &Value::Float64(held + 1.0),
        )
        .map_err(failed)?;
    let row = Row {
        writer,
        counter,
        stamp: PENDING,
        frontier,
        ops,
    };
    model.apply(&row).map_err(failed)?;
    Ok(row)
}

fn carried(n: u64) -> Result<u64, Failed> {
    let (me, them, third) = writers();
    let mut model = Fold::new(Kind::Count, Fold::TOP);
    let mut fold = Fold::new(Kind::Count, Fold::TOP);
    let mut first = None;
    for counter in 1..=n {
        let frontier = Frontier::new(vec![(them, counter - 1)]);
        let row = pending(them, &mut model, counter, frontier)?;
        fold.restore(&row, &me).map_err(failed)?;
        first.get_or_insert(row);
    }
    fold.refold().map_err(failed)?;
    let mut row = first.ok_or_else(|| failed("no row is carried"))?;
    row.frontier = Frontier::new(vec![(third, 1)]);
    let before = fold.work.waited;
    fold.replace(&them, 1, Some(&row)).map_err(failed)?;
    Ok(fold.work.waited - before)
}

fn spent(n: u64) -> Result<u64, Failed> {
    let (me, them, _) = writers();
    let mut model = Fold::new(Kind::Count, Fold::TOP);
    let mut fold = Fold::new(Kind::Count, Fold::TOP);
    for counter in 1..=n {
        let frontier = Frontier::new(vec![(them, counter - 1)]);
        let row = pending(them, &mut model, counter, frontier)?;
        fold.restore(&row, &me).map_err(failed)?;
    }
    for counter in 1..=n {
        let frontier = Frontier::new(vec![(them, n), (me, counter - 1)]);
        let row = pending(me, &mut model, counter, frontier)?;
        fold.restore(&row, &me).map_err(failed)?;
    }
    fold.refold().map_err(failed)?;
    let before = fold.work.waited;
    for counter in (1..=n).rev() {
        fold.replace(&them, counter, None).map_err(failed)?;
        fold.spend(&them, counter).map_err(failed)?;
    }
    Ok(fold.work.waited - before)
}

fn returning(n: u64) -> Result<u64, Failed> {
    let (me, _, third) = writers();
    let mut model = Fold::new(Kind::Count, Fold::TOP);
    let mut fold = Fold::new(Kind::Count, Fold::TOP);
    let mut own = Vec::new();
    for counter in 1..=n {
        let frontier = Frontier::new(vec![(me, counter - 1)]);
        own.push(pending(me, &mut model, counter, frontier)?);
    }
    for row in own.iter().rev() {
        fold.restore(row, &me).map_err(failed)?;
    }
    for counter in 1..=n {
        let frontier = Frontier::new(vec![(me, n), (third, counter - 1)]);
        let row = pending(third, &mut model, counter, frontier)?;
        fold.restore(&row, &me).map_err(failed)?;
    }
    let before = fold.work.waited;
    fold.refold().map_err(failed)?;
    Ok(fold.work.waited - before)
}

fn reclaimed_gates(dir: &Path, n: usize, m: usize) -> Result<bool, Failed> {
    let unit = "rows replayed";
    let (small, large) = (reclaimed(dir, n)?, reclaimed(dir, m)?);
    println!(
        "stays: {n} and {m} records reclaimed in one field: {} and {} rows replayed, {} and {} renders, {} and {} allocations",
        small.0, large.0, small.1, large.1, small.2, large.2
    );
    let mut pass = super::linear(
        3,
        "reclaimed records replay",
        unit,
        n as u64,
        small.0,
        large.0,
    );
    pass &= super::linear(
        3,
        "reclaimed records render",
        "renders",
        n as u64,
        small.1,
        large.1,
    );
    Ok(pass)
}

fn left_gates(dir: &Path) -> Result<bool, Failed> {
    let mut pass = true;
    for (leaving, name) in [
        (Leaving::Landed, "left once landed"),
        (Leaving::Typed, "left before landing"),
        (Leaving::Never, "typed with no read"),
    ] {
        let (small, large) = (left(dir, 100, leaving)?, left(dir, 1_000, leaving)?);
        pass &= super::flat(
            3,
            &format!("notes {name}, the most"),
            "folds held",
            100,
            small.0,
            large.0,
        );
        pass &= super::flat(
            3,
            &format!("notes {name}, at the end"),
            "folds held",
            100,
            small.1,
            large.1,
        );
    }
    Ok(pass)
}

pub(super) fn run(dir: &Path) -> Result<bool, Failed> {
    let unit = "rows replayed";
    let (n, m) = (500, 5_000);
    let mut pass = walks()?;
    pass &= super::none(
        3,
        "replay plain between keystrokes",
        unit,
        n as u64,
        between(dir, n)?,
        between(dir, m)?,
    );
    pass &= super::none(
        3,
        "replay own answer",
        unit,
        n as u64,
        answered(dir, n)?,
        answered(dir, m)?,
    );
    pass &= super::none(
        3,
        "replay passive follower of two",
        unit,
        n as u64,
        passive(dir, n)?,
        passive(dir, m)?,
    );
    pass &= super::none(
        3,
        "replay typist beside a feed",
        unit,
        n as u64,
        typist(dir, n)?,
        typist(dir, m)?,
    );
    let (small, large) = (alternating(dir, n)?, alternating(dir, m)?);
    pass &= super::linear(
        3,
        "replay refusals across two fields",
        unit,
        n as u64,
        small.0,
        large.0,
    );
    pass &= super::flat(
        3,
        "refusals across two fields resident",
        "folds held",
        n as u64,
        small.1,
        large.1,
    );
    pass &= reclaimed_gates(dir, n, m)?;
    let (small, large) = (held(dir, 100)?, held(dir, 1_000)?);
    pass &= super::linear(3, "followed folds", "folds held", 100, small.0, large.0);
    pass &= super::linear(3, "followed bytes", "bytes held", 100, small.2, large.2);
    pass &= super::flat(
        3,
        "folds past the follow's end",
        "folds held",
        100,
        small.1,
        large.1,
    );
    pass &= left_gates(dir)?;
    pass &= super::flat(
        3,
        "accepted inserts resident",
        "folds held",
        100,
        accepted(dir, 100)?,
        accepted(dir, 1_000)?,
    );
    Ok(pass)
}

fn walks() -> Result<bool, Failed> {
    let unit = "steps walked";
    let (n, m) = (500, 5_000);
    let mut pass = super::linear(
        4,
        "hold out a carried chain",
        unit,
        n,
        carried(n)?,
        carried(m)?,
    );
    pass &= super::linear(4, "spent under own rows", unit, n, spent(n)?, spent(m)?);
    pass &= super::linear(
        4,
        "own rows returning under carried",
        unit,
        n,
        returning(n)?,
        returning(m)?,
    );
    Ok(pass)
}
