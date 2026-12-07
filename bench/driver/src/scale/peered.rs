//! `peered [dir]`: another member's field-log rows placed on the rich `note`
//! (docs/spec/sync/peers.yaml, Placed, Return, Closed): each member a store with a session open,
//! the author's frames placed through `session().place`, the deployment's feed played in process.
//! Each count is taken at `n` and `10n` keystrokes:
//!
//! - `P2`: a keystroke's placement at 2 and 8 members, over a text of fixed length (a gate on
//!   allocations a placement) and a growing one (a table beside the author's own keystroke);
//! - `P3`: the feed after the frames, before them, re-resolving the last row and refusing it;
//! - `P4`: a chain of three members on a row the deployment refuses, re-mints or refuses whole,
//!   each dependent an insert, a delete or a mark: every member and the deployment reach one
//!   value, the view moving no more often than an own chain's, and the lowered push's bytes;
//! - `P7`: frames reversed and shuffled, and a field the member has not landed, placed at its
//!   landing: rows a wait woke, rows left waiting;
//! - `P8`: a store reopened with frames waiting on a lost one;
//! - `P10`: a record standing on placed rows names their author's frame;
//! - `P11`: a closed session's placed rows, and an own row standing on them, lowered;
//! - `P12`: a whole-record rejection heard by a member that links after it, kept across a
//!   restart, and the log's answer that drops the row;
//! - `P13`: frames across a rotation inside an open session, two pushes under each writer: one
//!   counter a frame, no equivocation, and each queued record's chain read at its frame.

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
    framed(device, me, sent)
}

/// A write of `value` whose call names it as its argument, with its frame.
fn argued(device: &mut Device, me: u32, value: Value) -> Result<(Sent, Frame), Failed> {
    let sent = device.argued(Object::from([(NOTE.to_owned(), value)]))?;
    framed(device, me, sent)
}

fn framed(device: &Device, me: u32, sent: Sent) -> Result<(Sent, Frame), Failed> {
    let counter = device
        .store
        .session()
        .vector()?
        .into_iter()
        .find(|(author, _)| *author == me)
        .map(|(_, counter)| counter)
        .ok_or_else(|| failed("the keystroke queued no frame"))?;
    let seed = seed(me)?;
    let frame = device
        .store
        .session()
        .send(counter, &mut |bytes| seed.framed(bytes))?
        .ok_or_else(|| failed("the keystroke's frame is gone"))?;
    Ok((sent, frame))
}

/// Author `me`'s seed, whose key signs its frames.
fn seed(me: u32) -> Result<seal::Seed, Failed> {
    seal::Seed::take(vec![u8::try_from(me).unwrap_or(u8::MAX); 32]).ok_or_else(|| failed("a seed"))
}

/// The links of author `me`, the directory naming the key of every author `signers` names.
fn links(
    store: &storage::EmbeddedStore,
    me: u32,
    signers: &[u32],
) -> Result<remote::link::Links, Failed> {
    let mut links = remote::link::Links::open(store, me, seed(me)?, true)?;
    let mut listed = std::collections::BTreeMap::new();
    for signer in signers {
        listed.insert(*signer, seed(*signer)?.key());
    }
    links.listed(listed);
    Ok(links)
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
                .place(std::slice::from_ref(&frame), &[], &[])?;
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
                    .place(std::slice::from_ref(frame), &[], &[])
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
            .place(std::slice::from_ref(frame), &[], &[])?;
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
        let placed =
            before.others[0]
                .store
                .session()
                .place(std::slice::from_ref(frame), &[], &[])?;
        skipped += usize::from(placed.fields == 0);
    }
    let fed_first = before.others[0].value()? == before.author.value()? && skipped == k;

    let mut resolved = World::open(dir, &format!("peered-p3-resolved-{k}"), 2)?;
    let typed = resolved.type_k(k, true)?;
    for (_, frame) in &typed {
        resolved.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[], &[])?;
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
            .place(std::slice::from_ref(frame), &[], &[])?;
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
                .place(std::slice::from_ref(frame), &[], &[])?;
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
                .place(std::slice::from_ref(frame), &[], &[])?;
            waits += placed.waits;
            early += placed.fields;
        }
        unlanded.store.fields().changed()?;
        let base = world.log[0].clone();
        unlanded.fed_under(vec![&base], 5)?;
        let (waiting, woken) = unlanded.store.session().waiting()?;
        let same = unlanded.value()? == world.author.value()?;
        // docs/spec/sync/peers.yaml, Placed: each frame waits on the row it lacks, the author's
        // later frames on the row behind the one before them, so the landing wakes one wait and
        // the frames place in turn from it.
        let pass = waits == k && early == 0 && waiting == 0 && woken == 1 && same;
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
                    .place(std::slice::from_ref(frame), &[], &[])?;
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
            .place(std::slice::from_ref(&typed[lost].1), &[], &[])?;
        let (after, woken) = other.store.session().waiting()?;
        let same = other.value()? == world.author.value()?;
        // docs/spec/sync/peers.yaml, Placed: the frame above the lost one waits on its row; the
        // author's later frames wait behind it on the row, out of this index, and place in turn
        // once its arrival wakes the one.
        let pass = waiting == 1
            && kept == waiting
            && woken_open == 0
            && placed.fields == k - lost
            && woken == 1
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
        "1, the frame above the lost one; the rest wait in turn on the row",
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
            .place(std::slice::from_ref(frame), &[], &[])?;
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

/// How the deployment decided the author's row `S`.
#[derive(Clone, Copy, Debug)]
enum Fate {
    /// Its record ran and its row was refused: the feed carries the refusal.
    Refused,
    /// Its record ran and its row was written at head, re-minted.
    Resolved,
    /// Its record was refused whole and logged nothing: a verdict asks, the log answers.
    Unlogged,
}

/// What B's dependent `D` does to `S`'s text.
#[derive(Clone, Copy, Debug)]
enum Shape {
    Insert,
    Delete,
    Mark,
}

/// The rich value `value` with `text` in place of its text, its marks kept.
fn retexted(value: Option<&Value>, text: &str) -> Value {
    let marks = match value {
        Some(Value::Object(object)) => object
            .get("marks")
            .cloned()
            .unwrap_or(Value::Array(Vec::new())),
        _ => Value::Array(Vec::new()),
    };
    Value::Object(Object::from([
        ("text".to_owned(), Value::String(text.to_owned())),
        ("marks".to_owned(), marks),
    ]))
}

fn marked(text: &str, from: u32, to: u32) -> Value {
    let mark = Object::from([
        ("from".to_owned(), Value::Float64(f64::from(from))),
        ("to".to_owned(), Value::Float64(f64::from(to))),
        ("key".to_owned(), Value::String("bold".to_owned())),
        ("value".to_owned(), Value::Boolean(true)),
    ]);
    Value::Object(Object::from([
        ("text".to_owned(), Value::String(text.to_owned())),
        ("marks".to_owned(), Value::Array(vec![Value::Object(mark)])),
    ]))
}

/// The deployment's model: the log applied, each row run at its stated view.
struct Model {
    fold: Fold,
    stamp: u64,
}

impl Model {
    fn open(log: &[Row]) -> Result<Self, Failed> {
        let mut fold = Fold::new(Kind::Rich, Fold::TOP);
        for logged in log {
            fold.apply(logged).map_err(failed)?;
        }
        Ok(Self {
            fold,
            stamp: u64::try_from(log.len()).unwrap_or(u64::MAX),
        })
    }

    /// `writer`'s row `counter` written whole as `value` at `view` (head where none), minting
    /// from `mint`, and logged.
    fn run(
        &mut self,
        view: Option<&sequence::fold::Frontier>,
        (writer, counter): (&sequence::Writer, u64),
        mint: u64,
        value: &Value,
    ) -> Result<Row, Failed> {
        let frontier = view.cloned().unwrap_or_else(|| self.fold.frontier());
        let ops = self
            .fold
            .write(view, (writer, counter), (writer, mint), value)
            .map_err(failed)?;
        self.stamp += 1;
        self.fold
            .settle(writer, counter, self.stamp)
            .map_err(failed)?;
        Ok(Row {
            writer: *writer,
            counter,
            stamp: self.stamp,
            frontier,
            ops,
        })
    }

    fn logged(&mut self, row: &Row) -> Row {
        self.stamp += 1;
        stamped(row, self.stamp)
    }
}

/// One member's answer to `S`: the feed's row, or the verdict and the log's answer.
fn decide(
    member: &mut Device,
    fate: Fate,
    logged: &Row,
    counter: storage::Turn,
) -> Result<(), Failed> {
    match fate {
        Fate::Refused => member.feed(vec![(logged, true)]).map(|_| ()),
        Fate::Resolved => member.feed(vec![(logged, false)]).map(|_| ()),
        Fate::Unlogged => {
            member.store.session().retract(1, counter, None)?;
            let asked = member.store.fields().asking(64)?;
            if asked.is_empty() {
                return Err(failed("a rejected frame's row was not asked"));
            }
            member.store.fields().unlogged(&asked)?;
            Ok(())
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "a gate's checks, each one clause of its line"
)]
struct Chained {
    same: bool,
    absent: bool,
    present: bool,
    lowered: bool,
    stood: bool,
    moves: usize,
    expected: usize,
    ops: usize,
    rest: bool,
}

fn moves(values: &[Option<Value>]) -> usize {
    values.windows(2).filter(|pair| pair[0] != pair[1]).count()
}

/// docs/spec/fields/log.yaml, Lowered, Spent: A's `S`, B's `D` on it and C's `D2` on both; the
/// deployment decides `S` as `fate`, and C hears the log's answer before `D`'s Head or after it.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario's steps, in the order they land"
)]
fn chained(
    dir: &Path,
    k: usize,
    fate: Fate,
    shape: Shape,
    answer_first: bool,
) -> Result<Chained, Failed> {
    let label = format!("peered-p4-{k}-{fate:?}-{shape:?}-{answer_first}");
    let mut world = World::open(dir, &label, 3)?;
    let typed = world.type_k(k, true)?;
    let settled = world.stamp(&typed)?;
    for other in &mut world.others {
        other.feed(settled.iter().map(|row| (row, false)).collect())?;
    }
    let mut text = BASE.to_owned();
    for at in 0..k {
        text.push(char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)));
    }
    let (sent_s, frame_s) = keystroke(&mut world.author, 1, &format!("{text}S"))?;
    let row_s = row(&sent_s)?.clone();
    for other in &world.others {
        other
            .store
            .session()
            .place(std::slice::from_ref(&frame_s), &[], &[])?;
    }
    let at = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let d = match shape {
        Shape::Insert => rich(&format!("{text}Sd")),
        Shape::Delete => rich(&text),
        Shape::Mark => marked(&format!("{text}S"), at, at + 1),
    };
    let (sent_d, frame_d) = argued(&mut world.others[0], 2, d)?;
    let row_d = row(&sent_d)?.clone();
    world.others[1]
        .store
        .session()
        .place(std::slice::from_ref(&frame_d), &[], &[])?;
    let shown = world.others[1].value()?;
    let d2 = retexted(shown.as_ref(), &format!("{}e", text_of(shown.clone())));
    let (sent_d2, frame_d2) = argued(&mut world.others[1], 3, d2)?;
    let queued_d = world.others[0].queued(&sent_d)?;
    let stood = world.others[0]
        .store
        .fields()
        .needs(std::slice::from_ref(&queued_d))?
        .is_some();

    let mut model = Model::open(&world.log)?;
    let logged_s = match fate {
        Fate::Resolved => model.run(
            None,
            (&row_s.writer, row_s.counter),
            1_000_000,
            &rich(&format!("{text}T")),
        )?,
        Fate::Refused | Fate::Unlogged => model.logged(&row_s),
    };
    let mut seen = vec![world.others[0].value()?];
    decide(&mut world.others[0], fate, &logged_s, frame_s.turn())?;
    seen.push(world.others[0].value()?);
    let field = world.others[0].queued(&sent_d)?;
    let lowered = Row::decode(&field.row).map_err(|_| failed("a lowered row"))?;
    let expected = field
        .expected
        .clone()
        .ok_or_else(|| failed("D sends no expected"))?;
    let unstood = world.others[0]
        .store
        .fields()
        .needs(std::slice::from_ref(&queued_d))?
        .is_none();
    let names_s = lowered.frontier.get(&row_s.writer) >= row_s.counter;
    let head_d = model.run(
        Some(&lowered.frontier),
        (&lowered.writer, lowered.counter),
        2_000_000,
        &expected,
    )?;
    world.others[0].merged(&sent_d)?;
    world.others[0].feed(vec![(&head_d, false)])?;
    seen.push(world.others[0].value()?);
    world.others[0]
        .store
        .session()
        .place(std::slice::from_ref(&frame_d2), &[], &[])?;

    if answer_first {
        decide(&mut world.others[1], fate, &logged_s, frame_s.turn())?;
        world.others[1].feed(vec![(&head_d, false)])?;
    } else {
        if !matches!(fate, Fate::Unlogged) {
            return Err(failed("the feed brings S's answer before D's Head"));
        }
        world.others[1].feed(vec![(&head_d, false)])?;
        decide(&mut world.others[1], fate, &logged_s, frame_s.turn())?;
    }
    let field_d2 = world.others[1].queued(&sent_d2)?;
    let lowered_d2 = Row::decode(&field_d2.row).map_err(|_| failed("a lowered row"))?;
    let expected_d2 = field_d2
        .expected
        .ok_or_else(|| failed("D2 sends no expected"))?;
    let names_d = lowered_d2.frontier.get(&row_d.writer) >= row_d.counter
        || lowered_d2.frontier.get(&row_s.writer) >= row_s.counter;
    let head_d2 = model.run(
        Some(&lowered_d2.frontier),
        (&lowered_d2.writer, lowered_d2.counter),
        3_000_000,
        &expected_d2,
    )?;
    world.others[1].merged(&sent_d2)?;
    world.others[1].feed(vec![(&head_d2, false)])?;
    world.others[0].feed(vec![(&head_d2, false)])?;

    let model_value = model.fold.value(None).map_err(failed)?;
    let (b, c) = (world.others[0].value()?, world.others[1].value()?);
    let same = b == c && b.as_ref() == Some(&model_value);
    let final_text = text_of(Some(model_value.clone()));
    let unmarked = match &model_value {
        Value::Object(object) => {
            matches!(object.get("marks"), Some(Value::Array(marks)) if marks.is_empty())
        }
        _ => false,
    };
    let absent = !final_text.contains('S');
    let present = final_text.contains('e')
        && match shape {
            Shape::Insert => final_text.contains('d'),
            Shape::Delete => true,
            Shape::Mark => unmarked,
        }
        && (!matches!(fate, Fate::Resolved) || final_text.contains('T'));
    let mut rest = true;
    for member in &world.others {
        let (waiting, _) = member.store.session().waiting()?;
        let asking = member.store.fields().asking(1)?.len();
        let pending = member.store.fields().pending(&member.place())?;
        if waiting != 0 || asking != 0 || pending {
            line(&format!(
                "P4 {shape:?} {fate:?}: a member at rest holds {waiting} waiting rows, {asking} \
                 asks, pending {pending}"
            ));
        }
        rest &= waiting == 0 && asking == 0 && !pending;
    }
    Ok(Chained {
        same,
        absent,
        present,
        lowered: !names_s && !names_d,
        stood: stood && unstood,
        moves: moves(&seen),
        expected: expected.encode().len(),
        ops: field.row.len(),
        rest,
    })
}

/// The own chain of the same shape: B's `S0` refused, or re-minted where `fate` re-mints, under
/// its `S1`, which the deployment runs at head with the argument it sent. Answers the moves B's
/// view takes from `S0`'s answer through `S1`'s.
fn own_chain(dir: &Path, k: usize, shape: Shape, fate: Fate) -> Result<usize, Failed> {
    let mut world = World::open(dir, &format!("peered-p4-own-{k}-{shape:?}-{fate:?}"), 2)?;
    let typed = world.type_k(k, true)?;
    let rows = world.stamp(&typed)?;
    world.others[0].feed(rows.iter().map(|row| (row, false)).collect())?;
    let mut text = BASE.to_owned();
    for at in 0..k {
        text.push(char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)));
    }
    let at = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    let member = &mut world.others[0];
    let (sent_s0, _) = argued(member, 2, rich(&format!("{text}S")))?;
    let s1 = match shape {
        Shape::Insert => rich(&format!("{text}Sd")),
        Shape::Delete => rich(&text),
        Shape::Mark => marked(&format!("{text}S"), at, at + 1),
    };
    let (sent_s1, _) = argued(member, 2, s1.clone())?;
    let row_s1 = row(&sent_s1)?.clone();
    let mut model = Model::open(&world.log)?;
    let mut seen = vec![member.value()?];
    match fate {
        Fate::Resolved => {
            let row_s0 = row(&sent_s0)?.clone();
            let head = model.run(
                None,
                (&row_s0.writer, row_s0.counter),
                1_000_000,
                &rich(&format!("{text}T")),
            )?;
            member.merged(&sent_s0)?;
            member.feed(vec![(&head, false)])?;
        }
        Fate::Refused | Fate::Unlogged => member.named(&sent_s0)?,
    }
    seen.push(member.value()?);
    let head = model.run(None, (&row_s1.writer, row_s1.counter), 2_000_000, &s1)?;
    member.merged(&sent_s1)?;
    member.feed(vec![(&head, false)])?;
    seen.push(member.value()?);
    Ok(moves(&seen))
}

/// docs/spec/fields/log.yaml, Lowered, Spent; docs/spec/sync/peers.yaml, Released
fn p4(dir: &Path) -> Result<bool, Failed> {
    let mut held = true;
    let (mut cases, mut passed) = (0u64, 0u64);
    for shape in [Shape::Insert, Shape::Delete, Shape::Mark] {
        let refused = own_chain(dir, N, shape, Fate::Refused)?;
        let resolved = own_chain(dir, N, shape, Fate::Resolved)?;
        for (fate, first) in [
            (Fate::Refused, true),
            (Fate::Resolved, true),
            (Fate::Unlogged, true),
            (Fate::Unlogged, false),
        ] {
            let run = chained(dir, N, fate, shape, first)?;
            let own = if matches!(fate, Fate::Resolved) {
                resolved
            } else {
                refused
            };
            let pass = run.same
                && run.absent
                && run.present
                && run.lowered
                && run.stood
                && run.rest
                && run.moves <= own;
            line(&format!(
                "P4 {shape:?} {fate:?} {}: B, C and the deployment byte-equal {}, A's text \
                 absent {}, B's and C's change present {}, D and D2 lowered past what left {}, D \
                 waits until B answers S {}, B's view moved {} times against {own} for the own \
                 chain, nothing held at rest {}: {pass}",
                if first { "answer first" } else { "Head first" },
                run.same,
                run.absent,
                run.present,
                run.lowered,
                run.stood,
                run.moves,
                run.rest,
            ));
            held &= pass;
            cases += 1;
            passed += u64::from(pass);
        }
    }
    line(&super::gate(
        "P4",
        "peered: chained frames past a record that left, every member at rest after",
        "cases held",
        (N as u64, N as u64),
        (passed, passed),
        &format!("= {cases}, each shape and fate"),
        passed == cases,
    ));
    let small = chained(dir, N, Fate::Refused, Shape::Insert, true)?;
    let large = chained(dir, 10 * N, Fate::Refused, Shape::Insert, true)?;
    line(&format!(
        "{}",
        serde_json::json!({
            "table": "P4 expected bytes, one lowered push",
            "n": N,
            "expected": small.expected,
            "expectedM": large.expected,
            "row": small.ops,
            "rowM": large.ops,
        })
    ));
    Ok(held)
}

/// docs/spec/sync/peers.yaml, Closed: a closed session's placed rows go; an own row standing on
/// them is lowered, so its write lands as that view renders it and their text lands nowhere.
fn p11(dir: &Path, k: usize) -> Result<bool, Failed> {
    let mut dropped = World::open(dir, &format!("peered-p11-dropped-{k}"), 2)?;
    let typed = dropped.type_k(k, true)?;
    for (_, frame) in &typed {
        dropped.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[], &[])?;
    }
    dropped.others[0].store.session().close()?;
    let gone = text_of(dropped.others[0].value()?) == BASE;

    let mut kept = World::open(dir, &format!("peered-p11-kept-{k}"), 2)?;
    let typed = kept.type_k(k, true)?;
    for (_, frame) in &typed {
        kept.others[0]
            .store
            .session()
            .place(std::slice::from_ref(frame), &[], &[])?;
    }
    let own = format!("{}!", text_of(kept.others[0].value()?));
    let (sent, _) = argued(&mut kept.others[0], 2, rich(&own))?;
    kept.others[0].store.session().close()?;
    let field = kept.others[0].queued(&sent)?;
    let lowered = Row::decode(&field.row).map_err(|_| failed("a lowered row"))?;
    let expected = field.expected;
    let named = lowered.frontier.get(&kept.log[0].writer) > kept.log[0].counter;
    let shown = text_of(kept.others[0].value()?);
    let mut model = Model::open(&kept.log)?;
    let answered = match &expected {
        Some(expected) => {
            let head = model.run(
                Some(&lowered.frontier),
                (&lowered.writer, lowered.counter),
                2_000_000,
                expected,
            )?;
            kept.others[0].merged(&sent)?;
            kept.others[0].feed(vec![(&head, false)])?;
            text_of(kept.others[0].value()?)
        }
        None => String::new(),
    };
    let landed = model.fold.value(None).map_err(failed)?;
    let want = format!("{BASE}!");
    let held = gone
        && !named
        && expected.as_ref().map(|value| text_of(Some(value.clone()))) == Some(want.clone())
        && answered == want
        && text_of(Some(landed)) == want;
    line(&format!(
        "P11 {k}: closing drops the placed rows {gone}; the own row standing on them is lowered \
         past them {}, sends {:?}, shows {shown:?} until its answer, which ends at {answered:?}: \
         {held}",
        !named,
        expected.map(|value| text_of(Some(value))),
    ));
    Ok(held)
}

fn sent(links: &mut remote::link::Links, to: u32) -> Vec<u8> {
    links
        .effects()
        .filter_map(|effect| match effect {
            remote::link::Effect::Send { link, bytes } if link == to => Some(bytes),
            _ => None,
        })
        .flatten()
        .collect()
}

/// docs/spec/fields/log.yaml, Spent: A's record is rejected whole before B links to A; B
/// hears the verdict as the link opens, keeps the question across a restart, and drops `S` at
/// the log's answer.
fn p12(dir: &Path) -> Result<bool, Failed> {
    let mut world = World::open(dir, "peered-p12", 2)?;
    let (_, frame_s) = keystroke(&mut world.author, 1, &format!("{BASE}S"))?;
    world.others[0]
        .store
        .session()
        .place(std::slice::from_ref(&frame_s), &[], &[])?;
    let shown = text_of(world.others[0].value()?) == format!("{BASE}S");
    let (a, b) = (seed(1)?.key(), seed(2)?.key());
    let mut author = links(&world.author.store, 1, &[1, 2])?;
    author.settled(&world.author.store, frame_s.turn(), true, Vec::new())?;
    author.effects().for_each(drop);
    let before = world.others[0].store.fields().asking(8)?.len();
    author.opened(&world.author.store, 7, b)?;
    let mut member = links(&world.others[0].store, 2, &[1, 2])?;
    member.opened(&world.others[0].store, 7, a)?;
    let hello = sent(&mut member, 7);
    author.received(&world.author.store, 7, &hello)?;
    let replayed = sent(&mut author, 7);
    member.received(&world.others[0].store, 7, &replayed)?;
    member.effects().for_each(drop);
    let heard = world.others[0].store.fields().asking(8)?.len();
    let reopened = world.others.remove(0).reopen()?;
    reopened.store.fields().reading(&[reopened.place()])?;
    let asked = reopened.store.fields().asking(8)?;
    let kept = asked.len();
    reopened.store.fields().unlogged(&asked)?;
    let dropped = text_of(reopened.value()?) == BASE;
    let after = reopened.store.fields().asking(8)?.len();
    let held = shown && before == 0 && heard == 1 && kept == 1 && dropped && after == 0;
    line(&format!(
        "P12: B shows S {shown}; asks before linking {before}, after the link opens {heard}, after a restart {kept}; the log's answer drops S {dropped}, asks left {after}: {held}"
    ));
    Ok(held)
}

/// docs/spec/sync/peers.yaml, Stamp, Chain: the author pushes two records under its writer W,
/// rotates inside the open session (both move to its fresh writer S), and pushes twice more under
/// S. Every frame takes its own counter, so the member places all five with no equivocation; and
/// each queued record's chain, read at the frame the session keys it by, is the one its author's
/// outbox keeps, where reading it at its push's counter plus one read another frame's.
fn p13(dir: &Path) -> Result<bool, Failed> {
    let mut world = World::open(dir, "peered-p13", 2)?;
    let mut frames = Vec::new();
    for text in ["a", "ab"] {
        frames.push(keystroke(&mut world.author, 1, &format!("{BASE}{text}"))?.1);
    }
    world.author.store.replica().rotate()?;
    for text in ["abc", "abcd"] {
        frames.push(keystroke(&mut world.author, 1, &format!("{BASE}{text}"))?.1);
    }
    let counters: Vec<u64> = frames.iter().map(|frame| frame.counter).collect();
    let mut distinct = counters.clone();
    distinct.sort_unstable();
    distinct.dedup();
    let placed = world.others[0].store.session().place(&frames, &[], &[])?;
    let forked = placed.forked.len();
    let queue = world.author.store.remote().envelope();
    let (mut whole, mut old, mut records) = (0usize, 0usize, 0usize);
    let mut cursor: Option<(i64, String)> = None;
    while let Some(queued) = queue.after(cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))? {
        let push = queued.push;
        cursor = Some((push.commit_seq, push.mutation_id.clone()));
        let kept = world.author.store.outbox().chain(&push.mutation_id)?;
        let frame = world
            .author
            .store
            .session()
            .framed(push.commit_seq, push.counter)?;
        let member = world.others[0].store.session();
        records += 1;
        whole += usize::from(kept.is_some() && member.chain(1, frame)? == kept);
        old += usize::from(
            kept.is_some()
                && member.chain(1, storage::Turn::new(frame.draw, push.counter + 1))? == kept,
        );
    }
    let held = distinct.len() == counters.len()
        && placed.frames == frames.len()
        && forked == 0
        && records == 4
        && whole == records;
    line(&format!(
        "P13: frames across a rotation inside the session {counters:?}, placed {}, equivocations \
         {forked}; queued records {records}, chains read whole at their frame {whole}, at their \
         push's counter plus one {old}: {held}",
        placed.frames
    ));
    Ok(held)
}

pub fn run(dir: &Path) -> Result<bool, Failed> {
    let mut held = p2(dir)?;
    for k in [N, 10 * N] {
        held &= p3(dir, k)?;
    }
    held &= p4(dir)?;
    held &= p7(dir)?;
    held &= p8(dir)?;
    held &= p10(dir)?;
    held &= p11(dir, N)?;
    held &= p12(dir)?;
    held &= p13(dir)?;
    Ok(held)
}
