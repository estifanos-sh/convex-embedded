//! `bench-store twin restart [from] [count]`: a held field written after its store reopens
//! (docs/spec/fields/base.yaml, Restart), each seed's stale and older case.

use std::path::Path;

use value::{Object, Value};

use super::Out;
use super::history::Random;
use super::note::{HELD, Note, Shape};

/// What the restart cases counted.
#[derive(Default)]
pub(super) struct Restarted {
    /// The stale cases: a count written after a reopen by a client handed a landing token before
    /// it, and the other writer's landings kept past the device's own pending record.
    pub stale: u64,
    pub stale_landings: u64,
    /// The older cases, by the held field's kind in `HELD`: a set, map or list written after a
    /// reopen by a client handed a token before another writer's landings, and those landings.
    pub older: [u64; 3],
    pub older_landings: u64,
}

impl Restarted {
    pub(super) fn add(&mut self, other: &Self) {
        self.stale += other.stale;
        self.stale_landings += other.stale_landings;
        for (older, other) in self.older.iter_mut().zip(other.older) {
            *older += other;
        }
        self.older_landings += other.older_landings;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} counts written after a reopen from a token handed before it, over an own record pending and {} landings of another writer's kept past it, adding one increment and none of theirs again (base.yaml, Restart); {} written after a reopen from a token handed before {} landings of another writer's (set {}, map {}, list {}), each refused EMBEDDED_UNHELD and every landed member kept (base.yaml, Restart)",
            self.stale,
            self.stale_landings,
            self.older.iter().sum::<u64>(),
            self.older_landings,
            self.older[0],
            self.older[1],
            self.older[2]
        )
    }
}

/// Seed `seed`'s stale and older cases: what they counted, and the first failure.
pub(super) fn restart(seed: u32) -> (Restarted, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-restart-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Restarted::default();
    let (stale, older) = (dir.join("stale"), dir.join("older"));
    let failed = std::fs::create_dir_all(&stale)
        .and_then(|()| std::fs::create_dir_all(&older))
        .map_err(|error| format!("restart: threw {error}"))
        .and_then(|()| stale_case(&stale, seed, &mut counted))
        .and_then(|()| older_case(&older, seed, &mut counted))
        .err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

/// docs/spec/fields/base.yaml, Restart: a held count with a record of the device's own pending,
/// moved by one to three transitions of another writer, which its store keeps past that record.
/// The store reopens, and a client handed the store's landing token before it writes the count
/// from the document it read: the write is diffed at the state that token names, so it adds its
/// one increment and authors none of the other writer's again.
fn stale_case(dir: &Path, seed: u32, counted: &mut Restarted) -> Out<()> {
    let mut random = Random::new(seed ^ 0x7374_616c);
    let which = 3;
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let landings = 1 + random.below(3);
    let (mut note, name) = held_note(dir, seed, shape, which)?;
    let (field, ..) = HELD[which];
    note.put_held(field, held_added(which, &note.field_of(field)?, PENDING))?;
    let mut members = vec![PENDING];
    for _ in 0..landings {
        held_land(&note, &name, which, THEIRS)?;
        members.push(THEIRS);
    }
    let shown = note.field_of(field)?;
    if !held_holds(which, &shown, &members) {
        return Err(format!(
            "restart: the stale case's `{field}` shows {shown:?} before the reopen, not {members:?}"
        ));
    }
    let handed = note
        .store
        .fields()
        .landed()
        .map_err(|error| error.to_string())?;
    note = note.reopened()?;
    note.put_held_at(
        field,
        held_added(which, &shown, MINE),
        (Some(handed), "count"),
    )?;
    members.push(MINE);
    let (view, _) = note
        .store
        .fields()
        .held(&[], |holds| {
            holds
                .fields
                .get_mut(&name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?
                .read()
        })
        .map_err(|error| error.to_string())?;
    if !held_holds(which, &view, &members) {
        return Err(format!(
            "restart: `{field}`'s view is {view:?} after a write from a token handed before the \
             reopen, not the count of {members:?}: the write re-authored the other writer's \
             increments, its base read before the landings its store kept \
             (docs/spec/fields/base.yaml, Restart)"
        ));
    }
    counted.stale += 1;
    counted.stale_landings += u64::try_from(landings).unwrap_or(u64::MAX);
    Ok(())
}

/// docs/spec/fields/base.yaml, Restart: a held set, map or list with a record of the device's own
/// pending, which a client reads at the store's landing token; one to three transitions of another
/// writer then land through the store, each taking a token past it, and the store reopens. The
/// client writes the field from the document it read, the value its declared argument: the token
/// names a state before the landings the field reopened past, which the device no longer holds,
/// so the write is refused `EMBEDDED_UNHELD` and every member the landings added stays. Diffed
/// at the sequence the field reopened at, it would take them out, a lost update.
fn older_case(dir: &Path, seed: u32, counted: &mut Restarted) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6f6c_6472);
    let which = random.below(3) % 3;
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let landings = 1 + random.below(3);
    let (mut note, name) = held_note(dir, seed, shape, which)?;
    let (field, ..) = HELD[which];
    note.put_held(field, held_added(which, &note.field_of(field)?, PENDING))?;
    let read = note.field_of(field)?;
    let handed = note
        .store
        .fields()
        .landed()
        .map_err(|error| error.to_string())?;
    let mut members = vec![PENDING];
    for theirs in THEIRS_EACH.iter().copied().take(landings) {
        held_land(&note, &name, which, theirs)?;
        members.push(theirs);
    }
    let landed = note
        .store
        .fields()
        .landed()
        .map_err(|error| error.to_string())?;
    if landed < handed + u64::try_from(landings).unwrap_or(u64::MAX) {
        return Err(format!(
            "restart: the older case's {landings} landings took the store's tokens {handed} to \
             {landed}, not one each"
        ));
    }
    let shown = note.field_of(field)?;
    if !held_holds(which, &shown, &members) {
        return Err(format!(
            "restart: the older case's `{field}` shows {shown:?} before the reopen, not {members:?}"
        ));
    }
    note = note.reopened()?;
    let written = note.put_held_at(
        field,
        held_added(which, &read, MINE),
        (Some(handed), "members"),
    );
    let (view, _) = note
        .store
        .fields()
        .held(&[], |holds| {
            holds
                .fields
                .get_mut(&name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?
                .read()
        })
        .map_err(|error| error.to_string())?;
    if !held_holds(which, &view, &members) {
        return Err(format!(
            "restart: `{field}`'s view is {view:?} after a write from a token handed before \
             {landings} landings the field reopened past, not {members:?}: diffed at the sequence \
             it reopened at, the write took out what those landings added, a lost update \
             (docs/spec/fields/base.yaml, Restart)"
        ));
    }
    match written {
        Err(refused) if refused.contains(PENDING_TEXT) => {}
        Err(refused) => {
            return Err(format!(
                "restart: the older case's write threw {refused}, not EMBEDDED_UNHELD"
            ));
        }
        Ok(()) => {
            return Err(format!(
                "restart: the older case's write from a token before the landings `{field}` \
                 reopened past committed, not refused EMBEDDED_UNHELD"
            ));
        }
    }
    if let Some(older) = counted.older.get_mut(which) {
        *older += 1;
    }
    counted.older_landings += u64::try_from(landings).unwrap_or(u64::MAX);
    Ok(())
}

/// Seed `seed`'s note whose held field at `which` the store holds started at its first value:
/// the note, and the field's reference.
fn held_note(dir: &Path, seed: u32, shape: Shape, which: usize) -> Out<(Note, String)> {
    let note = Note::new(dir, seed, shape)?;
    let (field, ..) = HELD[which];
    note.paged_with(field, held_first(which))?;
    let (table, row, _) = note.place();
    let name = storage::reference(&table, &row, field);
    note.store
        .fields()
        .held(std::slice::from_ref(&name), |holds| {
            let mut held =
                storage::held::Field::seed(&held_kind(which), Some(&held_first(which)), &name)?;
            held.started();
            holds.fields.insert(name.clone(), held);
            holds.places.insert(
                name.clone(),
                storage::HeldPlace {
                    table: table.clone(),
                    row: row.clone(),
                    name: field.to_owned(),
                },
            );
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok((note, name))
}

/// Another writer's transition lands in the held field `name` through the store, taking its next
/// landing token: its record putting `member` in, folded into the head.
fn held_land(note: &Note, name: &str, which: usize, member: &str) -> Out<()> {
    note.store
        .fields()
        .held(&[name.to_owned()], |holds| {
            let held = holds
                .fields
                .get_mut(name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?;
            let added = held_added(which, &held.read()?, member);
            let sequence = held.sequence();
            let record = held.write(
                &added,
                sequence,
                (7, storage::held::Mutation::default()),
                &mut || Ok(true),
            )?;
            if let Some(record) = record {
                held.fold(record)?;
            }
            Ok(())
        })
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Each member another writer's landing adds in the older case, one a landing.
const THEIRS_EACH: [&str; 3] = ["b", "d", "e"];

/// What a held write refused `EMBEDDED_UNHELD` throws with (`StorageError::Unheld`).
const PENDING_TEXT: &str = "is not held on this device";

/// The member the other writer's transition adds, which the row keeps filed unrendered.
const THEIRS: &str = "b";
/// The member the device's record pending before that transition adds.
const PENDING: &str = "p";
/// The member the device's write from the document adds.
const MINE: &str = "c";

/// The held field of `HELD` at `which`: its kind as the store holds it.
fn held_kind(which: usize) -> sequence::Kind {
    use sequence::Kind;
    match which {
        0 => Kind::Set,
        1 => Kind::Map(Vec::new()),
        2 => Kind::List(Box::new(Kind::Value)),
        _ => Kind::Count,
    }
}

/// `value` of the held field at `which` with `member` put in: a set's or a list's member, a map's
/// key, or a count's increment (`b` two, any other one).
fn held_added(which: usize, value: &Value, member: &str) -> Value {
    match (which, value) {
        (0 | 2, Value::Array(members)) => {
            let mut members = members.clone();
            members.push(Value::String(member.to_owned()));
            Value::Array(members)
        }
        (1, Value::Object(keys)) => {
            let mut keys = keys.clone();
            keys.insert(member.to_owned(), Value::String(member.to_owned()));
            Value::Object(keys)
        }
        (_, Value::Float64(count)) => {
            Value::Float64(count + if member == THEIRS { 2.0 } else { 1.0 })
        }
        _ => held_added(which, &held_first(which), member),
    }
}

/// The held field's first value, the row's as its page carries it: a set, map or list of `a`, a
/// count of one.
fn held_first(which: usize) -> Value {
    match which {
        1 => Value::Object(Object::from([(
            "a".to_owned(),
            Value::String("a".to_owned()),
        )])),
        3 => Value::Float64(1.0),
        _ => Value::Array(vec![Value::String("a".to_owned())]),
    }
}

/// Whether `value` holds `members` and no other: a count, the first one with each one's
/// increment.
fn held_holds(which: usize, value: &Value, members: &[&str]) -> bool {
    let mut want: Vec<String> = std::iter::once("a")
        .chain(members.iter().copied())
        .map(str::to_owned)
        .collect();
    want.sort_unstable();
    let mut got: Vec<String> = match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => format!("{other:?}"),
            })
            .collect(),
        Value::Object(keys) => keys.iter().map(|(key, _)| key.to_owned()).collect(),
        Value::Float64(count) => {
            let expected = members.iter().fold(1.0, |sum, member| {
                sum + if *member == THEIRS { 2.0 } else { 1.0 }
            });
            return which == 3 && (*count - expected).abs() < f64::EPSILON;
        }
        _ => return false,
    };
    got.sort_unstable();
    got == want
}
