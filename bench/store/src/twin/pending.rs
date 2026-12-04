//! A drawn history's own-record case (docs/spec/fields/merge.yaml, Cut, Answered): one note with
//! two collaborative fields `a` and `b`, each landed on a row of the device's own. Another writer's
//! record 1 writes `b` and its record 2 writes `a`, neither landed on the device. The device's next
//! record writes `a`, and the deployment's run of it writes at head over that writer's record 2,
//! so its committed row names it. After the push's answer the device's view of the note is one
//! state: each field holds what its feed landed with the device's own records, as authored, on
//! top (`lean/Embedded/Snapshot.lean`, `pending_cut`), never the other writer's record 2 in `a`
//! without its record 1 in `b` (`carried_prefix`). The feed then lands both fields, `b` first half
//! the time, each field's page rendering nothing while the other's lags behind it, and a read of
//! each field again, as the driver reads every field of a row that waits (docs/spec/fields/log.yaml,
//! Unrendered), renders the note, which reads as the deployment's.

use std::path::Path;

use sequence::Writer;
use sequence::fold::{Bases, Fold};

use super::Out;
use super::history::Random;
use super::shown::{Note, Shape, committed, engine};

/// The mint the deployment's run at head writes from, past any the device's rows use.
const MINT: u64 = 50_000;
/// `b` lands before `a` this often.
const FIRST: f64 = 0.5;

#[derive(Default)]
pub(super) struct Pending {
    pub(super) cases: u64,
}

fn case(dir: &Path, seed: u32, counted: &mut Pending) -> Out<()> {
    let mut random = Random::new(seed ^ 0x7065_6e64);
    let a = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let b = Shape::ALL[(a as usize + 1 + random.below(2)) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed, a)?;
    let mut models = (
        Fold::new(a.kind(), Fold::TOP),
        Fold::new(b.kind(), Fold::TOP),
    );
    let mut bases = Bases::default();
    let first = note.put_to(a, a.edited(&mut random, &a.empty()))?;
    note.merged(&first, 1)?;
    let mine = note.writer()?;
    let Some(row) = &first.row else {
        return Err("pending: the first write carried no row".to_owned());
    };
    let base = sequence::fold::Row {
        stamp: 1,
        ..row.clone()
    };
    models.0.apply(&base).map_err(|error| engine(&error))?;
    note.feed(&[&base], false)?;
    let second = note.put_to(b, b.edited(&mut random, &b.empty()))?;
    note.merged(&second, 2)?;
    let Some(row) = &second.row else {
        return Err("pending: the second write carried no row".to_owned());
    };
    let base = sequence::fold::Row {
        stamp: 2,
        ..row.clone()
    };
    models.1.apply(&base).map_err(|error| engine(&error))?;
    note.feed_to(b, &mut bases, &[&base], false)?;
    let other = Writer([7; sequence::WRITER]);
    let head = models.1.value(None).map_err(|error| engine(&error))?;
    let theirs_b = committed(&mut models.1, (&other, 1), 1, &b.marked(&head, "w"), 3)?;
    let head = models.0.value(None).map_err(|error| engine(&error))?;
    let theirs_a = committed(&mut models.0, (&other, 2), 2, &a.marked(&head, "w"), 4)?;
    let shown = note.value_of(a)?;
    let wrote = note.put_to(a, a.edited(&mut random, &shown))?;
    let head = models.0.value(None).map_err(|error| engine(&error))?;
    let at_head = committed(
        &mut models.0,
        (&mine, wrote.dot),
        MINT,
        &a.marked(&head, "z"),
        5,
    )?;
    note.replaced(&wrote)?;
    let (read_a, read_b) = (note.value_of(a)?, note.value_of(b)?);
    if a.compared(&read_a) != a.compared(&wrote.shown) {
        return Err(format!(
            "pending: after the answer `a` reads {read_a:?}, not its own record as authored {:?} \
             (`b` reads {read_b:?})",
            wrote.shown
        ));
    }
    if b.compared(&read_b) != b.compared(&second.shown) {
        return Err(format!(
            "pending: after the answer `b` reads {read_b:?}, not what it landed {:?}",
            second.shown
        ));
    }
    if random.next() < FIRST {
        note.feed_to(b, &mut bases, &[&theirs_b], false)?;
        note.feed(&[&theirs_a, &at_head], false)?;
    } else {
        note.feed(&[&theirs_a, &at_head], false)?;
        note.feed_to(b, &mut bases, &[&theirs_b], false)?;
    }
    for shape in [a, b] {
        note.feed_to(shape, &mut Bases::default(), &[], false)?;
    }
    for (shape, model) in [(a, &mut models.0), (b, &mut models.1)] {
        let want = model.value(None).map_err(|error| engine(&error))?;
        let read = note.value_of(shape)?;
        if shape.compared(&read) != shape.compared(&want) {
            return Err(format!(
                "pending: `{}` landed reads {read:?}, the deployment's {want:?}",
                shape.field()
            ));
        }
    }
    counted.cases += 1;
    Ok(())
}

/// Seed `seed`'s own-record case: what it counted, and its failure.
pub(super) fn pending(seed: u32) -> (Pending, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-pending-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Pending::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, Some(format!("pending: threw {error}")));
    }
    let failed = case(&dir, seed, &mut counted).err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}
