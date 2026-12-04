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
use super::shown::{Note, Shape, committed, engine, texted};

/// The other writer's marks, one a page; no drawn edit writes a capital.
const MARKS: [&str; 4] = ["O", "P", "Q", "R"];
/// The mint each of the other writer's rows starts from, apart from the device's.
const MINT: u64 = 60_000;

/// What the case drew and counted.
#[derive(Default)]
pub(super) struct Paged {
    pub cases: u64,
    pub pages: u64,
    pub writes: u64,
    pub marks: u64,
}

impl Paged {
    pub(super) fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        self.pages += other.pages;
        self.writes += other.writes;
        self.marks += other.marks;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} paged landings ({} feed pages, {} local writes between pages, {} other writer's marks kept) (log.yaml, Unrendered)",
            self.cases, self.pages, self.writes, self.marks
        )
    }
}

/// Whether `value` holds the other writer's `mark` as [`Shape::marked`] wrote it.
fn holds(shape: Shape, value: &Value, mark: &str) -> bool {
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

fn case(dir: &Path, seed: u32, counted: &mut Paged) -> Out<()> {
    let mut random = Random::new(seed ^ 0x7061_6765);
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let pages = 2 + random.below(MARKS.len() - 1);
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
    let other = Writer([9; sequence::WRITER]);
    let mut stamp = 2;
    let mut theirs = Vec::with_capacity(pages);
    for (page, mark) in MARKS.iter().take(pages).enumerate() {
        let head = model.value(None).map_err(|error| engine(&error))?;
        let nth = u64::try_from(page).unwrap_or(u64::MAX) + 1;
        theirs.push(committed(
            &mut model,
            (&other, nth),
            MINT * nth,
            &shape.marked(&head, mark),
            stamp,
        )?);
        stamp += 1;
    }
    let mut sent = Vec::with_capacity(pages);
    for (page, row) in theirs.iter().enumerate() {
        let last = page + 1 == pages;
        let shown = note.value()?;
        note.feed(&[row], !last)?;
        counted.pages += 1;
        if last {
            break;
        }
        if shape.compared(&note.value()?) != shape.compared(&shown) {
            return Err(format!(
                "paged: page {} of {pages} rendered before the last: read {:?}, shown {shown:?}",
                page + 1,
                note.value()?
            ));
        }
        let written = shape.edited(&mut random, &shown);
        let put = note.put(written.clone())?;
        if shape.compared(&put.shown) != shape.compared(&written) {
            return Err(format!(
                "paged: a write between pages {} and {} showed {:?}, it wrote {written:?}",
                page + 1,
                page + 2,
                put.shown
            ));
        }
        counted.writes += 1;
        sent.push(put);
    }
    for put in &sent {
        let Some(row) = &put.row else {
            return Err("paged: a write between pages carried no row".to_owned());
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
    for mark in MARKS.iter().take(pages) {
        if !holds(shape, &read, mark) {
            return Err(format!(
                "paged: the other writer's {mark} is lost: read {read:?} ({} writes between {pages} pages)",
                sent.len()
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
