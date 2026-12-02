//! hybrid.md's typists over the chunk core, counted with the real codec: a 2,000-char seed, two
//! keystrokes a push (3% caret jumps, 5% deletes, or 50% under churn), a fold a round, 30% of
//! syncs skipped. It reports chunk bytes a live char beside their cause (the segments section's
//! bytes, apart from the text), row bytes a record, and what a check reads: the head chunk holding the router (the field's
//! control, build3.md §8), the chunks its spans route to, its own row, and its writer's dictionary
//! entry until it has an index, with the plain value counted apart. With marks (wmarkspike.md's
//! cost runs), a mark over 1 to 32 chars comes every `marks` keystrokes, and its own check is
//! counted apart from the keystrokes'.

use std::collections::BTreeSet;

use sequence::chunk::ChosenSet;
use sequence::chunk::fold::Bound;
use sequence::chunk::key::{El, levels};
use sequence::chunk::marks::Marks;
use sequence::chunk::op::{Op, Row};
use serde_json::json;
use value::Value;

use super::world::{DICTIONARY_ENTRY, Dev, Out, Random, World, fault, key_bytes, ratio};

pub(super) struct Typists {
    pub(super) writers: usize,
    pub(super) ops: usize,
    pub(super) deletes: f64,
    pub(super) bound: Bound,
    pub(super) rule: &'static str,
    pub(super) seed: usize,
    /// A mark every this many keystrokes; 0 for none.
    pub(super) marks: usize,
}

const MARK_KEYS: [&str; 3] = ["b", "i", "a"];

fn mark(d: &mut Dev, world: &mut World) -> Out<()> {
    let n = d.len(world)?;
    let key = MARK_KEYS
        .get(world.random.below(MARK_KEYS.len()))
        .copied()
        .unwrap_or("b");
    let value = if key == "a" {
        (world.random.next() >= 0.3).then(|| Value::String(format!("u{}", world.random.below(4))))
    } else {
        (world.random.next() < 0.5).then_some(Value::Boolean(true))
    };
    let pos = world.random.below(n.max(1));
    let len = 1 + world.random.below(32);
    d.mark(world, pos, len, key, value)
}

fn keystroke(d: &mut Dev, world: &mut World, caret: &mut usize, deletes: f64) -> Out<()> {
    let n = d.len(world)?;
    let roll = world.random.next();
    if roll < 0.03 || *caret > n {
        *caret = world.random.below(n + 1);
    }
    if roll > 1.0 - deletes && *caret > 0 {
        d.erase(world, *caret - 1, 1)?;
        *caret -= 1;
        return Ok(());
    }
    d.kind(world, *caret, 1)?;
    *caret += 1;
    Ok(())
}

#[expect(clippy::too_many_lines, reason = "one run and its counts")]
pub(super) fn typists(run: &Typists) -> Out<serde_json::Value> {
    let seed: String = ".".repeat(run.seed);
    let mut world = World::new(0, run.bound, Random::new(1), 0.0)?;
    world.field = super::world::Container::new(&seed, run.bound)?;
    world.quiet = true;
    world.letters = true;
    let mut devices: Vec<Dev> = (0..run.writers)
        .map(|index| Dev::new(index + 1, &world))
        .collect::<Out<_>>()?;
    let mut carets = vec![0usize; run.writers];
    for (index, caret) in carets.iter_mut().enumerate() {
        *caret = (index * run.seed) / run.writers.max(1);
    }
    let (mut pushes, mut records, mut row_bytes) = (0usize, 0usize, 0usize);
    let (mut check_docs, mut check_bytes, mut routed_total) = (0usize, 0usize, 0usize);
    let mut looked = 0usize;
    let (mut typed, mut marks, mut mark_docs, mut mark_spans, mut mark_rows) = (0, 0, 0, 0, 0);
    let (mut mark_routed, mut mark_maps, mut mark_looked, mut mark_away) = (0, 0, 0, 0);
    for _ in 0..run.ops / 2 {
        for (index, d) in devices.iter_mut().enumerate() {
            let caret = carets.get_mut(index).ok_or("caret")?;
            for _ in 0..2 {
                keystroke(d, &mut world, caret, run.deletes)?;
                typed += 1;
                if run.marks > 0 && typed % run.marks == 0 {
                    mark(d, &mut world)?;
                }
            }
        }
        for d in &mut devices {
            let before = world.rows.len();
            d.send(&mut world, 64)?;
            let call = world.rows.get(before..).unwrap_or_default();
            if call.is_empty() {
                continue;
            }
            pushes += 1;
            let mut routed = BTreeSet::new();
            let mut row = 0;
            let head = world.field.router.first().ok_or("an empty router")?;
            for rec in call {
                records += 1;
                let bytes = Row {
                    ops: rec.ops.clone(),
                }
                .encode(Row::OWN, Some(rec.writer.tie()))
                .map_err(fault)?
                .len();
                row += bytes;
                let mut read = ChosenSet::default();
                let mut own = BTreeSet::new();
                for op in &rec.ops {
                    for span in op.spans() {
                        for piece in world
                            .field
                            .maps
                            .current(span, u32::MAX, &mut read)
                            .map_err(super::world::fault)?
                        {
                            if let Some(inc) = piece.run.first().and_then(El::incarnation) {
                                routed.insert(inc);
                                own.insert(inc);
                            }
                        }
                    }
                }
                if let [Op::Mark { spans, .. }] = rec.ops.as_slice() {
                    marks += 1;
                    mark_spans += spans.len();
                    mark_rows += bytes;
                    let away = own.iter().filter(|inc| **inc != head).count();
                    mark_routed += own.len();
                    mark_maps += read.len();
                    mark_looked += usize::from(d.index.is_none());
                    mark_away += away;
                    mark_docs += 4 + usize::from(d.index.is_none()) + read.len() + away;
                }
            }
            row_bytes += row;
            let mut control = value::Writer::new();
            world.field.router.write(&mut control);
            let mut bytes = control.finish().len() + row;
            let mut docs = 4;
            if d.index.is_none() {
                docs += 1;
                looked += 1;
                bytes += DICTIONARY_ENTRY;
            }
            for inc in
                std::iter::once(head).chain(routed.iter().copied().filter(|inc| *inc != head))
            {
                if let Some(chunk) = world.field.store.chunks.get(&inc) {
                    bytes += chunk.encode().map_err(super::world::fault)?.len();
                }
                if inc != head {
                    docs += 1;
                }
            }
            routed_total += routed.len();
            check_docs += docs;
            check_bytes += bytes;
        }
        world.fold()?;
        for d in &mut devices {
            if world.random.next() >= 0.3 {
                d.sync(&mut world)?;
            }
        }
    }
    world.fold()?;
    let (mut chunk_bytes, mut keys, mut deepest, mut segments) = (0usize, 0usize, 0usize, 0usize);
    let (mut section, mut stretches) = (0usize, 0usize);
    for entry in world.field.router.entries() {
        let Some(chunk) = world.field.store.chunks.get(&entry.inc) else {
            continue;
        };
        let encoded = chunk.encode().map_err(super::world::fault)?;
        let mut bare = chunk.clone();
        bare.marks = Marks::default();
        section += encoded.len() + 1 - bare.encode().map_err(super::world::fault)?.len();
        stretches += sequence::chunk::codec::Chunk::decode(&encoded, chunk.inc)
            .map_err(|refusal| refusal.to_string())?
            .marks
            .stretches
            .len();
        chunk_bytes += encoded.len();
        keys += key_bytes(&chunk.text.segs)?;
        for seg in &chunk.text.segs {
            segments += 1;
            deepest = deepest.max(levels(&seg.run));
        }
    }
    let mut router = value::Writer::new();
    world.field.router.write(&mut router);
    let router = router.finish().len();
    let live = world.field.text().chars().max(1);
    let marked = (run.marks > 0).then(|| {
        json!({
            "every": run.marks,
            "ops": marks,
            "check: docs/mark": ratio(mark_docs, marks),
            "check: chunks routed/mark": ratio(mark_routed, marks),
            "check: chunks past the head/mark": ratio(mark_away, marks),
            "check: maps/mark": ratio(mark_maps, marks),
            "check: dictionary reads/mark": ratio(mark_looked, marks),
            "spans/mark": ratio(mark_spans, marks),
            "row: bytes/mark": ratio(mark_rows, marks),
            "stretches": stretches,
            "sectionBytes/liveChar": ratio(section, live),
            "sectionBytes/stretch": ratio(section, stretches),
        })
    });
    Ok(json!({
        "typists": format!(
            "{}: {}w x {}, {}",
            if run.deletes >= 0.5 { "churn" } else { "typing" },
            run.writers,
            run.ops,
            run.rule
        ),
        "marks": marked,
        "value": live,
        "chunks": world.field.router.entries().len(),
        "segments": segments,
        "deepest": deepest,
        "rekeys": world.field.rekeys,
        "most segments a chunk held": world.field.most_segments,
        "router entries renumbered a re-key": ratio(world.field.renumbered, world.field.rekeys),
        "chunkBytes/liveChar": ratio(chunk_bytes, live),
        "keyBytes/liveChar": ratio(keys, live),
        "keyBytes/segment": ratio(keys, segments),
        "dictionary: writers": world.writers.given(),
        "dictionary: reads a push": ratio(looked, pushes),
        "routerBytes": router,
        "row: bytes/record": ratio(row_bytes, records),
        "check: docs/push": ratio(check_docs, pushes),
        "check: bytes/push net of V": ratio(check_bytes, pushes),
        "check: chunks routed/push": ratio(routed_total, pushes),
    }))
}

pub(super) const RULES: [(&str, Bound); 3] = [
    (
        "4k",
        Bound {
            bytes: 4096,
            chars: usize::MAX,
            runs: Bound::RUNS,
        },
    ),
    (
        "paged",
        Bound {
            bytes: usize::MAX,
            chars: 32_768,
            runs: Bound::RUNS,
        },
    ),
    (
        "1k",
        Bound {
            bytes: 1024,
            chars: usize::MAX,
            runs: Bound::RUNS,
        },
    ),
];
