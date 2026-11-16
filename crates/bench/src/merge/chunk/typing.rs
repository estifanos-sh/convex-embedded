//! hybrid.md's typists over the chunk core, counted with the real codec: a 2,000-char seed, two
//! keystrokes a push (3% caret jumps, 5% deletes, or 50% under churn), a fold a round, 30% of
//! syncs skipped. It reports chunk bytes a live char beside their cause (the segments section's
//! bytes, apart from the text), row bytes a record, and what a check reads: the head chunk holding the router (the field's
//! control, build3.md §8), the chunks its spans route to, its own row, and its writer's dictionary
//! entry until it has an index, with the plain value counted apart.

use std::collections::BTreeSet;

use rustc_hash::FxHashSet;
use sequence::chunk::fold::Bound;
use sequence::chunk::key::{levels, El};
use sequence::chunk::op::Row;
use serde_json::json;

use super::world::{key_bytes, ratio, Dev, Out, Random, World, DICTIONARY_ENTRY};

pub(super) struct Typists {
    pub(super) writers: usize,
    pub(super) ops: usize,
    pub(super) deletes: f64,
    pub(super) bound: Bound,
    pub(super) rule: &'static str,
    pub(super) seed: usize,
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
    let mut world = World::new(0, run.bound, Random::new(1), 0.0, false);
    world.field = super::world::Container::new(&seed, run.bound, false);
    world.quiet = true;
    world.letters = true;
    let mut devices: Vec<Dev> = (0..run.writers)
        .map(|index| Dev::new(index + 1, &world))
        .collect();
    let mut carets = vec![0usize; run.writers];
    for (index, caret) in carets.iter_mut().enumerate() {
        *caret = (index * run.seed) / run.writers.max(1);
    }
    let (mut pushes, mut records, mut row_bytes) = (0usize, 0usize, 0usize);
    let (mut check_docs, mut check_bytes, mut routed_total) = (0usize, 0usize, 0usize);
    let mut looked = 0usize;
    for _ in 0..run.ops / 2 {
        for (index, d) in devices.iter_mut().enumerate() {
            let caret = carets.get_mut(index).ok_or("caret")?;
            keystroke(d, &mut world, caret, run.deletes)?;
            keystroke(d, &mut world, caret, run.deletes)?;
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
            for rec in call {
                records += 1;
                let bytes = Row {
                    ops: rec.ops.clone(),
                }
                .encode()
                .len();
                row += bytes;
                let mut read = FxHashSet::default();
                for op in &rec.ops {
                    for span in op.spans() {
                        for piece in world
                            .field
                            .maps
                            .current(span, u32::MAX, &mut read)
                            .map_err(super::world::fault)?
                        {
                            if let Some(El::Inc(inc)) = piece.run.first() {
                                routed.insert(*inc);
                            }
                        }
                    }
                }
            }
            row_bytes += row;
            let head = world.field.router.first().ok_or("an empty router")?;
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
    for entry in world.field.router.entries() {
        let Some(chunk) = world.field.store.chunks.get(&entry.inc) else {
            continue;
        };
        chunk_bytes += chunk.encode().map_err(super::world::fault)?.len();
        keys += key_bytes(&chunk.text.segs);
        for seg in &chunk.text.segs {
            segments += 1;
            deepest = deepest.max(levels(&seg.run));
        }
    }
    let mut router = value::Writer::new();
    world.field.router.write(&mut router);
    let router = router.finish().len();
    let live = world.field.head().chars().max(1);
    Ok(json!({
        "typists": format!(
            "{}: {}w x {}, {}",
            if run.deletes >= 0.5 { "churn" } else { "typing" },
            run.writers,
            run.ops,
            run.rule
        ),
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
