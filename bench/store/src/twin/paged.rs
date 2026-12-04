//! A field landing over several feed pages with local writes between them
//! (docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/base.yaml, Device): each seed draws a
//! note's rich text, object of plain keys or list of objects, lands it, then has another writer's
//! rows reach it one page at a time, the device writing the value its document shows between
//! every two pages. A page before the last renders nothing, each write shows what was written,
//! and once every record settles the note reads as the deployment's head with every one of the
//! other writer's marks in it: a write diffed against rows its document did not show would author
//! ops undoing them (principles.NoLoss).

use std::path::Path;

use sequence::Writer;
use sequence::fold::{Fold, Row};
use value::Value;

use super::Out;
use super::history::Random;
use super::shown::{Note, Sent, Shape, committed, engine, texted};

/// The other writer's marks, one a page; no drawn edit writes a capital.
const MARKS: [&str; 4] = ["O", "P", "Q", "R"];
/// The mint each of the other writer's rows starts from, apart from the device's.
const MINT: u64 = 60_000;
/// The window's first page carries an own record logged before its answer lands this often, the
/// feed waiting on that answer with the page's earlier rows filed (`Fed::Wait`).
const WAITED: f64 = 0.5;
/// The store loses power after a write in the window this often, the next write its fresh
/// writer's (docs/spec/sync/reclaim.yaml, Fresh).
const CUT: f64 = 0.5;
/// The store is a session member this often, and another member's frame carries a row standing
/// on the window's first row, which waits until that page files the row and then rises in the
/// same page (docs/spec/sync/peers.yaml, Placed): the page renders nothing still, and the row's
/// mark, which the log brings with the next page, is kept with the rest.
const RISEN: f64 = 0.5;
/// The other member's mark.
const PEERED: &str = "S";
/// A write between two pages is one mutation patching the field twice this often, the second
/// patch an edit of the first, while the field waits unrendered.
const TWICE: f64 = 0.5;

/// What the case drew and counted.
#[derive(Default)]
pub(super) struct Paged {
    pub cases: u64,
    pub pages: u64,
    pub writes: u64,
    pub marks: u64,
    pub waited: u64,
    pub cut: u64,
    pub risen: u64,
    pub twice: u64,
}

impl Paged {
    pub(super) fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        self.pages += other.pages;
        self.writes += other.writes;
        self.marks += other.marks;
        self.waited += other.waited;
        self.cut += other.cut;
        self.risen += other.risen;
        self.twice += other.twice;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} paged landings ({} feed pages, {} local writes between pages, {} beside a page waiting on an own answer, {} across a power cut, {} with a member's placed row risen in the window, {} mutations patching the field twice between pages, {} other writer's marks kept) (log.yaml, Unrendered)",
            self.cases,
            self.pages,
            self.writes,
            self.waited,
            self.cut,
            self.risen,
            self.twice,
            self.marks
        )
    }
}

/// Whether `value` holds the other writer's `mark` as [`Shape::marked`] wrote it.
pub(super) fn holds(shape: Shape, value: &Value, mark: &str) -> bool {
    match (shape, value) {
        (Shape::Rich, _) => texted(value).contains(mark),
        (Shape::Object, Value::Object(keys)) => keys.contains_key(mark),
        (Shape::Items, Value::Array(items)) => items.iter().any(|item| {
            matches!(item, Value::Object(item)
                if matches!(item.get("text"), Some(Value::String(text)) if text == mark))
        }),
        _ => false,
    }
}

/// The value the document shows written back, which authors nothing
/// (docs/spec/fields/base.yaml, Device), then a write of an edit of it, where `twice` one
/// mutation patching an edit and then an edit of that: both queued in `sent`.
fn typed(
    note: &mut Note,
    random: &mut Random,
    sent: &mut Vec<Sent>,
    (between, twice): (usize, bool),
) -> Out<()> {
    let shape = note.shape();
    let back = note.put(note.value()?)?;
    if back.row.as_ref().is_some_and(|row| !row.ops.is_empty()) {
        return Err(format!(
            "paged: the value written back after page {between} authored {} op(s)",
            back.row.as_ref().map_or(0, |row| row.ops.len())
        ));
    }
    sent.push(back);
    let mut patches = vec![shape.edited(random, &note.value()?)];
    if twice && let Some(first) = patches.first() {
        let second = shape.edited(random, first);
        patches.push(second);
    }
    let written = patches.last().cloned().unwrap_or(Value::Null);
    let put = note.put_each(shape, patches)?;
    if shape.compared(&put.shown) != shape.compared(&written) {
        return Err(format!(
            "paged: a write after page {between} showed {:?}, it wrote {written:?}",
            put.shown
        ));
    }
    sent.push(put);
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "one drawn case's steps, in the order the deployment logs them"
)]
fn case(dir: &Path, seed: u32, counted: &mut Paged) -> Out<()> {
    let mut random = Random::new(seed ^ 0x7061_6765);
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let pages = 2 + random.below(MARKS.len() - 1);
    let waited = random.next() < WAITED;
    let cut = random.next() < CUT;
    let risen = !waited && Random::new(seed ^ 0x7269_7365).next() < RISEN;
    let mut doubled = Random::new(seed ^ 0x7477_6963);
    let mut note = Note::new(dir, seed, shape)?;
    let mut model = Fold::new(shape.kind(), Fold::TOP);
    let mut value = shape.empty();
    for _ in 0..=random.below(6) {
        value = shape.edited(&mut random, &value);
    }
    let first = note.put(value)?;
    note.merged(&first, 1)?;
    let Some(row) = &first.row else {
        return Err("paged: the first write carried no row".to_owned());
    };
    let base = Row {
        stamp: 1,
        ..row.clone()
    };
    model.apply(&base).map_err(|error| engine(&error))?;
    note.feed(&[&base], false)?;
    if risen {
        note.store
            .session()
            .open(0)
            .map_err(super::deployment::held)?;
    }
    let other = Writer([9; sequence::WRITER]);
    let peer = Writer([7; sequence::WRITER]);
    let mut placed = None;
    let mut stamp = 2;
    let early = if waited {
        let shown = note.value()?;
        Some(note.put(shape.edited(&mut random, &shown))?)
    } else {
        None
    };
    let mut log = Vec::with_capacity(pages);
    for (page, mark) in MARKS.iter().take(pages).enumerate() {
        let head = model.value(None).map_err(|error| engine(&error))?;
        let nth = u64::try_from(page).unwrap_or(u64::MAX) + 1;
        let mut rows = vec![committed(
            &mut model,
            (&other, nth),
            MINT * nth,
            &shape.marked(&head, mark),
            stamp,
        )?];
        stamp += 1;
        if page == 0
            && let Some(Some(row)) = early.as_ref().map(|early| &early.row)
        {
            let logged = Row {
                stamp,
                ..row.clone()
            };
            model.apply(&logged).map_err(|error| engine(&error))?;
            rows.push(logged);
            stamp += 1;
        }
        if let Some(row) = placed.take() {
            rows.insert(0, row);
        }
        if page == 0 && risen {
            let head = model.value(None).map_err(|error| engine(&error))?;
            placed = Some(committed(
                &mut model,
                (&peer, 1),
                MINT * 7,
                &shape.marked(&head, PEERED),
                stamp,
            )?);
            stamp += 1;
        }
        log.push(rows);
    }
    if let Some(row) = &placed {
        return Err(format!(
            "paged: the member's row {row:?} found no page after the first"
        ));
    }
    if risen {
        let Some(row) = log.get(1).and_then(|rows| rows.first()) else {
            return Err("paged: no second page carries the member's row".to_owned());
        };
        let (table, row_id, field) = note.place();
        let frame = storage::push::Frame {
            author: 1,
            draw: 0,
            counter: 1,
            push: 0,
            stamp: 1,
            needs: Vec::new(),
            inserts: Vec::new(),
            fields: vec![storage::push::FieldRow {
                table,
                row_id,
                field,
                row: Row {
                    stamp: sequence::fold::PENDING,
                    ..row.clone()
                }
                .encode(),
                digest: String::new(),
                argument: None,
                expected: None,
            }],
            held: Vec::new(),
            writer: Some(peer.0.to_vec()),
            succeeds: None,
            images: Vec::new(),
            unset: Vec::new(),
        };
        let shown = note.value()?;
        let offered = note
            .store
            .session()
            .place(&[frame], &[], &[])
            .map_err(super::deployment::held)?;
        if offered.waits != 1 || offered.fields != 0 {
            return Err(format!(
                "paged: the member's row named the window's first row and filed {} row(s), {} waiting, before it arrived",
                offered.fields, offered.waits
            ));
        }
        if shape.compared(&note.value()?) != shape.compared(&shown) {
            return Err(format!(
                "paged: a member's waiting row rendered: read {:?}, shown {shown:?}",
                note.value()?
            ));
        }
        counted.risen += 1;
    }
    let mut sent = Vec::with_capacity(4 * pages);
    for (page, filed) in log.iter().enumerate() {
        let more = page + 1 < pages;
        let mut shown = note.value()?;
        let rows: Vec<&Row> = filed.iter().collect();
        note.feed(&rows, more)?;
        counted.pages += 1;
        if let (0, Some(early)) = (page, &early) {
            if shape.compared(&note.value()?) != shape.compared(&shown) {
                return Err(format!(
                    "paged: a page waiting on an own record's answer rendered: read {:?}, shown {shown:?}",
                    note.value()?
                ));
            }
            typed(&mut note, &mut random, &mut sent, (page + 1, false))?;
            counted.waited += 1;
            shown = note.value()?;
            note.merged(early, rows.last().map_or(0, |row| row.stamp))?;
            note.feed(&rows, more)?;
        }
        if !more {
            break;
        }
        if shape.compared(&note.value()?) != shape.compared(&shown) {
            return Err(format!(
                "paged: page {} of {pages} rendered before the last: read {:?}, shown {shown:?}",
                page + 1,
                note.value()?
            ));
        }
        if cut && !sent.is_empty() && counted.cut == 0 {
            note = note.cut()?;
            counted.cut += 1;
        }
        let twice = doubled.next() < TWICE;
        typed(&mut note, &mut random, &mut sent, (page + 1, twice))?;
        counted.writes += 1;
        counted.twice += u64::from(twice);
    }
    for put in &sent {
        let Some(row) = &put.row else {
            note.merged(put, stamp)?;
            stamp += 1;
            continue;
        };
        let logged = Row {
            stamp,
            ..row.clone()
        };
        model.apply(&logged).map_err(|error| engine(&error))?;
        note.merged(put, stamp)?;
        note.feed(&[&logged], false)?;
        stamp += 1;
    }
    let want = model.value(None).map_err(|error| engine(&error))?;
    let read = note.value()?;
    if shape.compared(&read) != shape.compared(&want) {
        return Err(format!(
            "paged: the note's head: read {read:?}, the deployment's {want:?}"
        ));
    }
    let peered = risen.then_some(PEERED);
    for mark in MARKS.iter().take(pages).copied().chain(peered) {
        if !holds(shape, &read, mark) {
            return Err(format!(
                "paged: the other writer's {mark} is lost: read {read:?} ({} writes between {pages} pages{}{})",
                sent.len(),
                if early.is_some() {
                    ", a page waiting on an answer"
                } else {
                    ""
                },
                if counted.cut > 0 {
                    ", across a power cut"
                } else {
                    ""
                }
            ));
        }
        counted.marks += 1;
    }
    counted.cases += 1;
    Ok(())
}

/// Seed `seed`'s paged landing: what it counted, and its failure.
pub(super) fn paged(seed: u32) -> (Paged, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-paged-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Paged::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, Some(format!("paged: threw {error}")));
    }
    let failed = case(&dir, seed, &mut counted).err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

/// The work units a fold counted.
const fn units(work: &sequence::fold::Work) -> u64 {
    work.compares
        + work.steps
        + work.passed
        + work.walked
        + work.undone
        + work.redone
        + work.replayed
        + work.climbed
        + work.sought
        + work.corrected
        + work.rendered
        + work.excluded
        + work.reheld
        + work.reseated
        + work.waited
}

/// One window's fold work: `writes` writes of one key of an object after `backlog` of another
/// writer's rows, each writing another key again, filed in one page, waiting unrendered when
/// `windowed` and rendered otherwise: the value stays one size, so only the backlog grows.
/// Answers the first write's work units, where the writer's lens first moves past the window's
/// rows, each once (docs/spec/fields/merge.yaml, Positioned), each later write's, and the
/// register entries passed a write.
fn window(dir: &Path, (backlog, writes): (usize, usize), windowed: bool) -> Out<(u64, u64, u64)> {
    let seed = u32::try_from(backlog * 2 + usize::from(windowed)).unwrap_or(u32::MAX);
    let keyed = |pairs: &[(&str, f64)]| {
        Value::Object(
            pairs
                .iter()
                .map(|(key, at)| ((*key).to_owned(), Value::Float64(*at)))
                .collect(),
        )
    };
    let mut note = Note::new(dir, seed, Shape::Object)?;
    let mut model = Fold::new(Shape::Object.kind(), Fold::TOP);
    let first = note.put(keyed(&[("a", 0.0), ("b", 0.0)]))?;
    note.merged(&first, 1)?;
    let Some(row) = &first.row else {
        return Err("paged growth: the first write carried no row".to_owned());
    };
    let base = Row {
        stamp: 1,
        ..row.clone()
    };
    model.apply(&base).map_err(|error| engine(&error))?;
    note.feed(&[&base], false)?;
    let other = Writer([9; sequence::WRITER]);
    let mut theirs = Vec::with_capacity(backlog);
    for at in 0..backlog {
        let nth = u64::try_from(at).unwrap_or(u64::MAX) + 1;
        #[expect(clippy::cast_precision_loss, reason = "a count below 2^52")]
        let wrote = keyed(&[("a", nth as f64), ("b", 0.0)]);
        theirs.push(committed(
            &mut model,
            (&other, nth),
            MINT + nth,
            &wrote,
            nth + 1,
        )?);
    }
    let rows: Vec<&Row> = theirs.iter().collect();
    note.feed(&rows, windowed)?;
    let place = note.place();
    let (mut first, mut total, mut passed) = (0, 0, 0);
    for typed in 0..writes {
        let Value::Object(mut keys) = note.value()? else {
            return Err("paged growth: the object reads as no object".to_owned());
        };
        #[expect(clippy::cast_precision_loss, reason = "a count below 2^52")]
        keys.insert("b".to_owned(), Value::Float64(typed as f64 + 1.0));
        let before = note
            .store
            .fields()
            .work(&place)
            .map_err(super::deployment::held)?;
        note.put(Value::Object(keys))?;
        let after = note
            .store
            .fields()
            .work(&place)
            .map_err(super::deployment::held)?;
        let spent = units(&after) - units(&before);
        if typed == 0 {
            first = spent;
        } else {
            total += spent;
        }
        passed += after.corrected - before.corrected;
    }
    let writes = u64::try_from(writes.max(2)).unwrap_or(2);
    Ok((first, total / (writes - 1), passed / writes))
}

/// `twin paged growth [writes] [backlog]`: a write's fold work while a backlog of another
/// writer's rows waits unrendered, at the backlog and ten times it, beside the same writes once
/// the backlog rendered (docs/spec/fields/log.yaml, Unrendered; principles.Cost). Red when a
/// later write's work grows more than twofold while the value it writes stays one size; the
/// first write's, which moves the writer's lens past each of the window's rows once, is
/// reported beside it.
pub(super) fn growth(writes: usize, backlog: usize) -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-paged-growth-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        println!("paged growth: threw {error}");
        return false;
    }
    let mut measured = Vec::with_capacity(4);
    for backlog in [backlog, backlog * 10] {
        for windowed in [false, true] {
            match window(&dir, (backlog, writes), windowed) {
                Ok(work) => measured.push(work),
                Err(error) => {
                    println!("paged growth: {error}");
                    std::fs::remove_dir_all(&dir).ok();
                    return false;
                }
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    let [shown, unshown, shown10, unshown10] = measured[..] else {
        return false;
    };
    #[expect(clippy::cast_precision_loss, reason = "a ratio of counts")]
    let ratio = |small: u64, large: u64| large as f64 / small.max(1) as f64;
    let (rendered, windowed) = (ratio(shown.1, shown10.1), ratio(unshown.1, unshown10.1));
    let red = windowed > 2.0 || rendered > 2.0;
    println!(
        "paged growth: {writes} writes of an object's key; a later write's fold work units (register entries passed a write) at backlog {backlog} and {}: rendered {} ({}) -> {} ({}), {rendered:.2}x; unrendered {} ({}) -> {} ({}), {windowed:.2}x; the first write's, its lens moving past the window once: rendered {} -> {}, unrendered {} -> {}{}",
        backlog * 10,
        shown.1,
        shown.2,
        shown10.1,
        shown10.2,
        unshown.1,
        unshown.2,
        unshown10.1,
        unshown10.2,
        shown.0,
        shown10.0,
        unshown.0,
        unshown10.0,
        if red { "; RED" } else { "" }
    );
    !red
}
