//! `peered [dir]`: another member's field-log rows placed on the rich `note`
//! (docs/spec/sync/peers.yaml, Placed, Return, Closed): each member a store with a session open,
//! the author's frames placed through `session().place`, the deployment's feed played in process.
//! Each count is taken at `n` and `10n` keystrokes:
//!
//! - `P2`: a keystroke's placement at 2 and 8 members, over a text of fixed length (a gate on
//!   allocations a placement) and a growing one (a table beside the author's own keystroke);
//! - `P3`: the feed after the frames, before them, re-resolving the last row and refusing it;
//! - `P7`: frames reversed and shuffled, and a field the member has not landed, placed at its
//!   landing: rows a wait woke, rows left waiting;
//! - `P8`: a store reopened with frames waiting on a lost one;
//! - `P10`: a record standing on placed rows names their author's frame;
//! - `P11`: a closed session's placed rows, and those an own row stood on, which its answer ends.

use std::path::Path;

use sequence::Kind;
use sequence::fold::{Fold, Row};
use storage::push::Frame;
use value::{Object, Value};

use super::fold::{Device, NOTE, OUTLINES, Sent, rich, stamped, unlanded_device};
use crate::HEAP;

type Failed = storage::StorageError;

fn failed(said: impl std::fmt::Display) -> Failed {
    Failed::Unsatisfiable(said.to_string())
}

const N: usize = 100;
const WIDTH: usize = 64;
const BASE: &str = "base";

fn note(text: &str) -> Object {
    Object::from([(NOTE.to_owned(), rich(text))])
}

/// A member: a device on the note with a session open as `me`, its note read by an open view.
fn member(dir: &Path, label: &str, me: u32) -> Result<Device, Failed> {
    let device = Device::open_on(dir, label, OUTLINES, NOTE)?;
    device.store.session().open(me)?;
    device.store.fields().reading(&[device.place()])?;
    Ok(device)
}

/// One keystroke of `me`: its record, and its frame as it goes on a link.
fn keystroke(device: &mut Device, me: u32, text: &str) -> Result<(Sent, Frame), Failed> {
    let sent = device.put(note(text))?;
    let counter = device
        .store
        .session()
        .vector()?
        .into_iter()
        .find(|(author, _)| *author == me)
        .map(|(_, counter)| counter)
        .ok_or_else(|| failed("the keystroke queued no frame"))?;
    let frame = device
        .store
        .session()
        .send(counter)?
        .ok_or_else(|| failed("the keystroke's frame is gone"))?;
    Ok((sent, frame))
}

fn row(sent: &Sent) -> Result<&Row, Failed> {
    sent.row
        .as_ref()
        .ok_or_else(|| failed("a keystroke carried no row"))
}

/// The author, `1`, wrote the base and the deployment settled it; each other member placed its
/// frame and took the settled row from its feed.
struct World {
    author: Device,
    others: Vec<Device>,
    /// The deployment's log of the note, every row the author's.
    log: Vec<Row>,
}

impl World {
    fn open(dir: &Path, label: &str, members: usize) -> Result<Self, Failed> {
        let mut author = member(dir, &format!("{label}-1"), 1)?;
        let mut others = Vec::with_capacity(members - 1);
        for me in 2..=members {
            others.push(member(
                dir,
                &format!("{label}-{me}"),
                u32::try_from(me).unwrap_or(u32::MAX),
            )?);
        }
        let (sent, frame) = keystroke(&mut author, 1, BASE)?;
        let base = stamped(row(&sent)?, 1);
        author.merged(&sent)?;
        author.feed(vec![(&base, false)])?;
        for other in &mut others {
            other
                .store
                .session()
                .place(std::slice::from_ref(&frame), &[])?;
            other.feed(vec![(&base, false)])?;
        }
        Ok(Self {
            author,
            others,
            log: vec![base],
        })
    }

    /// `k` keystrokes of the author, each with its frame; the text grows, or keeps `WIDTH`
    /// characters with one changed.
    fn type_k(&mut self, k: usize, grows: bool) -> Result<Vec<(Sent, Frame)>, Failed> {
        let mut text: Vec<u8> = if grows {
            BASE.as_bytes().to_vec()
        } else {
            vec![b'x'; WIDTH]
        };
        let mut out = Vec::with_capacity(k);
        if !grows {
            out.push(keystroke(
                &mut self.author,
                1,
                &String::from_utf8_lossy(&text),
            )?);
        }
        for at in 0..k {
            let letter = b'a' + u8::try_from(at % 26).unwrap_or(0);
            if grows {
                text.push(letter);
            } else if let Some(slot) = text.get_mut(at % WIDTH) {
                *slot = if *slot == letter { b'x' } else { letter };
            }
            out.push(keystroke(
                &mut self.author,
                1,
                &String::from_utf8_lossy(&text),
            )?);
        }
        Ok(out)
    }

    fn stamp(&mut self, sent: &[(Sent, Frame)]) -> Result<Vec<Row>, Failed> {
        let mut rows = Vec::with_capacity(sent.len());
        for (sent, _) in sent {
            let stamp = u64::try_from(self.log.len() + 1).unwrap_or(u64::MAX);
            let settled = stamped(row(sent)?, stamp);
            self.log.push(settled.clone());
            rows.push(settled);
        }
        Ok(rows)
    }
}

fn line(text: &str) {
    println!("{text}");
}

/// docs/spec/sync/peers.yaml, Placed: a keystroke's placement at each member.
fn placing(
    dir: &Path,
    members: usize,
    k: usize,
    grows: bool,
) -> Result<(u64, usize, bool), Failed> {
    let mut world = World::open(dir, &format!("peered-p2-{members}-{k}-{grows}"), members)?;
    let typed = world.type_k(k, grows)?;
    let (mut allocated, mut filed) = (0, 0);
    for (_, frame) in &typed {
        for other in &world.others {
            let (usage, placed) = HEAP.measure(|| {
                other
                    .store
                    .session()
                    .place(std::slice::from_ref(frame), &[])
            });
            let placed = placed?;
            allocated += usage.allocated;
            filed += placed.fields;
        }
    }
    let shown = world.author.value()?;
    let mut same = true;
    for other in &world.others {
        same &= other.value()? == shown;
    }
    let placements = (typed.len() * world.others.len()).max(1) as u64;
    Ok((allocated / placements, filed, same))
}

/// The author's own keystroke into a growing text, allocations a keystroke.
fn own(dir: &Path, k: usize) -> Result<u64, Failed> {
    let mut world = World::open(dir, &format!("peered-p2-own-{k}"), 1)?;
    world.type_k(k, true)?;
    let (usage, typed) = HEAP.measure(|| world.type_k(1, true));
    typed?;
    Ok(usage.allocated)
}

fn p2(dir: &Path) -> Result<bool, Failed> {
    let mut held = true;
    for members in [2, 8] {
        let (small, filed_n, same_n) = placing(dir, members, N, false)?;
        let (large, filed_m, same_m) = placing(dir, members, 10 * N, false)?;
        let rows = |k: usize| (k + 1) * (members - 1);
        let counted = filed_n == rows(N) && filed_m == rows(10 * N) && same_n && same_m;
        line(&format!(
            "P2 {members} members: rows filed {filed_n} of {} and {filed_m} of {}, every member \
             renders the author's value {}",
            rows(N),
            rows(10 * N),
            same_n && same_m
        ));
        held &= counted;
        held &= super::flat(
            format!("P2 {members} members"),
            "peered: allocations to place a keystroke's frame, a fixed-length text",
            "bytes",
            N as u64,
            small,
            large,
        );
        let (grow_n, _, grow_same_n) = placing(dir, members, N, true)?;
        let (grow_m, _, grow_same_m) = placing(dir, members, 10 * N, true)?;
        let (own_n, own_m) = (own(dir, N)?, own(dir, 10 * N)?);
        held &= grow_same_n && grow_same_m;
        line(&format!(
            "{}",
            serde_json::json!({
                "table": format!("P2 {members} members, growing text"),
                "n": N,
                "placed": grow_n,
                "placedM": grow_m,
                "own": own_n,
                "ownM": own_m,
                "same": grow_same_n && grow_same_m,
            })
        ));
    }
    Ok(held)
}

/// docs/spec/fields/merge.yaml, Pending: the feed answers each placed dot once, in either order.
fn p3(dir: &Path, k: usize) -> Result<bool, Failed> {
    let mut after = World::open(dir, &format!("peered-p3-after-{k}"), 2)?;
    let typed = after.type_k(k, true)?;
    for (_, frame) in &typed {
        after.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[])?;
    }
    let rows = after.stamp(&typed)?;
    after.others[0].feed(rows.iter().map(|row| (row, false)).collect())?;
    let settled = after.others[0].value()? == after.author.value()?;

    let mut before = World::open(dir, &format!("peered-p3-before-{k}"), 2)?;
    let typed = before.type_k(k, true)?;
    let rows = before.stamp(&typed)?;
    before.others[0].feed(rows.iter().map(|row| (row, false)).collect())?;
    let mut skipped = 0;
    for (_, frame) in &typed {
        let placed = before.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[])?;
        skipped += usize::from(placed.fields == 0);
    }
    let fed_first = before.others[0].value()? == before.author.value()? && skipped == k;

    let mut resolved = World::open(dir, &format!("peered-p3-resolved-{k}"), 2)?;
    let typed = resolved.type_k(k, true)?;
    for (_, frame) in &typed {
        resolved.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[])?;
    }
    let mut rows = resolved.stamp(&typed)?;
    let last = rows.pop().ok_or_else(|| failed("no keystroke"))?;
    let mut model = Fold::new(Kind::Rich, Fold::TOP);
    for logged in resolved.log.iter().take(resolved.log.len() - 1) {
        model.apply(logged).map_err(failed)?;
    }
    let frontier = model.frontier();
    let shown = resolved
        .author
        .value()?
        .ok_or_else(|| failed("the note is empty"))?;
    let ops = model
        .write(
            None,
            (&last.writer, last.counter),
            (&last.writer, 1_000_000),
            &shown,
        )
        .map_err(failed)?;
    let again = Row {
        writer: last.writer,
        counter: last.counter,
        stamp: last.stamp,
        frontier,
        ops,
    };
    let mut fed: Vec<(&Row, bool)> = rows.iter().map(|row| (row, false)).collect();
    fed.push((&again, false));
    resolved.others[0].feed(fed)?;
    let replaced = resolved.others[0].value()? == Some(shown);

    let mut refused = World::open(dir, &format!("peered-p3-refused-{k}"), 2)?;
    let typed = refused.type_k(k, true)?;
    for (_, frame) in &typed {
        refused.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[])?;
    }
    let rows = refused.stamp(&typed)?;
    let mut fed: Vec<(&Row, bool)> = rows.iter().map(|row| (row, false)).collect();
    if let Some(last) = fed.last_mut() {
        last.1 = true;
    }
    refused.others[0].feed(fed)?;
    let mut text = BASE.to_owned();
    for at in 0..k - 1 {
        text.push(char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)));
    }
    let spent = refused.others[0].value()? == Some(rich(&text));
    let held = settled && fed_first && replaced && spent;
    line(&format!(
        "P3 {k}: the feed after the frames settles them {settled}, before them skips each \
         ({skipped} of {k}) {fed_first}, a re-resolved row replaces its dot {replaced}, a refused \
         one spends it {spent}: {held}"
    ));
    Ok(held)
}

/// A permutation of `0..k` from `seed`.
fn shuffled(k: usize, seed: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..k).collect();
    let mut state = seed;
    for at in (1..k).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let other = usize::try_from(state % (at as u64 + 1)).unwrap_or(0);
        order.swap(at, other);
    }
    order
}

/// Frames reaching a member in `order`: rows a wait woke, rows waiting at rest, the value.
fn ordered(
    dir: &Path,
    label: &str,
    k: usize,
    order: &[usize],
) -> Result<(u64, usize, bool), Failed> {
    let mut world = World::open(dir, label, 2)?;
    let typed = world.type_k(k, true)?;
    let other = &world.others[0];
    let (_, before) = other.store.session().waiting()?;
    for at in order {
        if let Some((_, frame)) = typed.get(*at) {
            other
                .store
                .session()
                .place(std::slice::from_ref(frame), &[])?;
        }
    }
    let (waiting, woken) = other.store.session().waiting()?;
    Ok((
        woken - before,
        waiting,
        other.value()? == world.author.value()?,
    ))
}

fn p7(dir: &Path) -> Result<bool, Failed> {
    let mut held = true;
    for (how, order) in [
        (
            "reversed",
            (|k: usize| (0..k).rev().collect::<Vec<_>>()) as fn(usize) -> Vec<usize>,
        ),
        ("shuffled", |k: usize| shuffled(k, 0x9e37_79b9)),
    ] {
        let (woken_n, waiting_n, same_n) =
            ordered(dir, &format!("peered-p7-{how}-{N}"), N, &order(N))?;
        let (woken_m, waiting_m, same_m) = ordered(
            dir,
            &format!("peered-p7-{how}-{}", 10 * N),
            10 * N,
            &order(10 * N),
        )?;
        let pass = woken_n <= N as u64
            && woken_m <= 10 * N as u64
            && waiting_n == 0
            && waiting_m == 0
            && same_n
            && same_m;
        line(&format!(
            "P7 {how}: every member renders the author's value {}, rows waiting at rest {waiting_n} \
             and {waiting_m}",
            same_n && same_m
        ));
        line(&super::gate(
            format!("P7 {how}"),
            "peered: rows a wait woke, frames out of counter order",
            "rows",
            (N as u64, 10 * N as u64),
            (woken_n, woken_m),
            "<= frames",
            pass,
        ));
        held &= pass;
    }
    for k in [N, 10 * N] {
        let mut world = World::open(dir, &format!("peered-p7-unlanded-{k}"), 2)?;
        let typed = world.type_k(k, true)?;
        let mut unlanded = unlanded_device(dir, &format!("peered-p7-unlanded-{k}-3"), BASE)?;
        unlanded.store.session().open(3)?;
        unlanded.store.fields().reading(&[unlanded.place()])?;
        let (mut waits, mut early) = (0, 0);
        for (_, frame) in &typed {
            let placed = unlanded
                .store
                .session()
                .place(std::slice::from_ref(frame), &[])?;
            waits += placed.waits;
            early += placed.fields;
        }
        unlanded.store.fields().changed()?;
        let base = world.log[0].clone();
        unlanded.fed_under(vec![&base], 5)?;
        let (waiting, woken) = unlanded.store.session().waiting()?;
        let same = unlanded.value()? == world.author.value()?;
        let pass = waits == k && early == 0 && waiting == 0 && woken == k as u64 && same;
        line(&format!(
            "P7 unlanded {k}: {waits} rows waited for the landing, {early} filed before it, {woken} \
             woken at it, {waiting} waiting after, the author's value {same}: {pass}"
        ));
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/sync/peers.yaml, Placed: rows waiting on a lost frame wait across a reopen, which
/// re-reads no frame, and its arrival files them.
fn p8(dir: &Path) -> Result<bool, Failed> {
    let mut held = true;
    let mut sizes = Vec::new();
    for k in [N, 10 * N] {
        let mut world = World::open(dir, &format!("peered-p8-{k}"), 2)?;
        let typed = world.type_k(k, true)?;
        let lost = k / 2;
        for (at, (_, frame)) in typed.iter().enumerate() {
            if at != lost {
                world.others[0]
                    .store
                    .session()
                    .place(std::slice::from_ref(frame), &[])?;
            }
        }
        let (waiting, _) = world.others[0].store.session().waiting()?;
        let other = world.others.remove(0).reopen()?;
        other.store.fields().reading(&[other.place()])?;
        let (kept, woken_open) = other.store.session().waiting()?;
        let shown = other.value()?;
        let placed = other
            .store
            .session()
            .place(std::slice::from_ref(&typed[lost].1), &[])?;
        let (after, woken) = other.store.session().waiting()?;
        let same = other.value()? == world.author.value()?;
        let pass = waiting == k - lost - 1
            && kept == waiting
            && woken_open == 0
            && placed.fields == k - lost
            && woken == (k - lost - 1) as u64
            && after == 0
            && same
            && shown.is_some();
        line(&format!(
            "P8 {k}: {waiting} rows waiting on frame {}, {kept} after the reopen with {woken_open} \
             rows woken by it, its arrival filed {} ({woken} woken), {after} waiting after, the \
             author's value {same}: {pass}",
            lost + 1,
            placed.fields
        ));
        sizes.push(waiting as u64);
        held &= pass;
    }
    line(&super::gate(
        "P8 index",
        "peered: rows waiting on one lost frame, the index's entries",
        "entries",
        (N as u64, 10 * N as u64),
        (sizes[0], sizes[1]),
        "the rows above the lost frame",
        held,
    ));
    Ok(held)
}

/// docs/spec/sync/peers.yaml, Return: a record standing on placed rows names their author's
/// frame, and none once the feed settled them.
fn p10(dir: &Path) -> Result<bool, Failed> {
    let mut world = World::open(dir, "peered-p10", 2)?;
    let typed = world.type_k(3, true)?;
    for (_, frame) in &typed {
        world.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[])?;
    }
    let last = typed.last().map_or_default(|(_, frame)| frame.counter);
    let shown = text_of(world.others[0].value()?);
    let (_, standing) = keystroke(&mut world.others[0], 2, &format!("{shown}!"))?;
    let named = standing
        .needs
        .iter()
        .any(|need| need.author == 1 && need.counter == last);
    let rows = world.stamp(&typed)?;
    world.others[0].feed(rows.iter().map(|row| (row, false)).collect())?;
    let (_, after) = keystroke(&mut world.others[0], 2, &format!("{shown}!?"))?;
    let none = after.needs.iter().all(|need| need.author != 1);
    let held = named && none;
    line(&format!(
        "P10: a record on placed rows needs their author's frame {last} {named}, none once the \
         feed settled them {none}: {held}; the author gone (the escape): not run: waits for \
         wsession2"
    ));
    Ok(held)
}

fn text_of(value: Option<Value>) -> String {
    match value {
        Some(Value::Object(object)) => match object.get("text") {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// The deployment's run of `sent`, a member's own row, at a head that lacks every row its frontier
/// names past the log: written whole, as a record's run writes its field.
fn compiled(log: &[Row], sent: &Row, value: &Value) -> Result<Row, Failed> {
    let mut model = Fold::new(Kind::Rich, Fold::TOP);
    for logged in log {
        model.apply(logged).map_err(failed)?;
    }
    let frontier = model.frontier();
    let ops = model
        .write(
            None,
            (&sent.writer, sent.counter),
            (&sent.writer, 2_000_000),
            value,
        )
        .map_err(failed)?;
    Ok(Row {
        writer: sent.writer,
        counter: sent.counter,
        stamp: u64::try_from(log.len() + 1).unwrap_or(u64::MAX),
        frontier,
        ops,
    })
}

/// docs/spec/sync/peers.yaml, Closed
fn p11(dir: &Path, k: usize) -> Result<bool, Failed> {
    let mut dropped = World::open(dir, &format!("peered-p11-dropped-{k}"), 2)?;
    let typed = dropped.type_k(k, true)?;
    for (_, frame) in &typed {
        dropped.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[])?;
    }
    dropped.others[0].store.session().close()?;
    let gone = text_of(dropped.others[0].value()?) == BASE;

    let mut results = Vec::new();
    for close in [true, false] {
        let mut kept = World::open(dir, &format!("peered-p11-kept-{k}-{close}"), 2)?;
        let typed = kept.type_k(k, true)?;
        for (_, frame) in &typed {
            kept.others[0]
                .store
                .session()
                .place(std::slice::from_ref(frame), &[])?;
        }
        let own = format!("{}!", text_of(kept.others[0].value()?));
        let (sent, _) = keystroke(&mut kept.others[0], 2, &own)?;
        if close {
            kept.others[0].store.session().close()?;
        }
        let stays = text_of(kept.others[0].value()?) == own;
        let mine = row(&sent)?.clone();
        let answer = compiled(&kept.log, &mine, &rich(&own))?;
        kept.others[0].merged(&sent)?;
        kept.others[0].feed(vec![(&answer, false)])?;
        let ended = text_of(kept.others[0].value()?) == own;
        results.push((stays, ended));
    }
    let held = gone && results.iter().all(|(stays, ended)| *stays && *ended);
    line(&format!(
        "P11 {k}: closing drops the placed rows {gone}; a row the own record stood on stays \
         through the close {} and its answer ends it with the text once {}; open, the answer \
         compiled without them ends them {}: {held}",
        results[0].0, results[0].1, results[1].1
    ));
    Ok(held)
}

pub(crate) fn run(dir: &Path) -> Result<bool, Failed> {
    let mut held = p2(dir)?;
    for k in [N, 10 * N] {
        held &= p3(dir, k)?;
    }
    held &= p7(dir)?;
    held &= p8(dir)?;
    held &= p10(dir)?;
    held &= p11(dir, N)?;
    Ok(held)
}
