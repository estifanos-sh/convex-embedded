//! A session's writers in a held field (docs/spec/sync/peers.yaml, Placed): a member the field's
//! dictionary has not indexed is held under one index past every index the dictionary gives,
//! `MEMBER + place`, its place in the session, on every member alike, its own included, so every
//! member orders two members' keys at one position as every other does. A frame spells them as
//! names (docs/spec/fields/ids.yaml, Named): place 0 its author, place `1 + m` member `m`.

use sequence::chunk::codec::Names;
use sequence::chunk::fold::Edited;
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, El, Part, Run, Tie, Who};
use sequence::chunk::op::{Op, Row};
use sequence::chunk::text::Span;
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::StorageError;

/// The first index a session's member is held under. The dictionary indexes writers from 0 in
/// the order the deployment admits them, and a first state keeps no `_id` at or above this one,
/// so it never reaches the top half of the indexes, and `u32::MAX` stays a container field's
/// unindexed own writer.
const MEMBER: u32 = sequence::chunk::fold::DICTIONARY;

/// The index member `place` of the session is held under.
pub(super) const fn index(place: u32) -> u32 {
    MEMBER.saturating_add(place)
}

/// The writer member `place` of the session is held as.
#[must_use]
pub(super) const fn member(place: u32) -> Who {
    Who::Index(index(place))
}

/// The session place an index holds, when it is one.
const fn place(who: Who) -> Option<u32> {
    match who {
        Who::Index(index) if index >= MEMBER && index < u32::MAX => Some(index - MEMBER),
        Who::Index(_) | Who::Named(_) => None,
    }
}

/// `ops` as a frame of member `me` spells them, its own writer, by name or by its member index,
/// place 0 and member `m` place `1 + m`, and how many names the spelling takes: one past the
/// highest place it names.
fn spelled(ops: &[Op], me: u32) -> (Vec<Op>, u32) {
    let mut out = ops.to_vec();
    let mut places = 1;
    for op in &mut out {
        rename(op, &mut |who| {
            let who = match place(who) {
                Some(at) if at == me => Who::OWN,
                Some(at) => Who::Named(at.saturating_add(1)),
                None => who,
            };
            if let Who::Named(at) = who {
                places = places.max(at.saturating_add(1));
            }
            who
        });
    }
    (out, places)
}

/// The ops of a frame `author` sent, held, renamed where they stand: its place 0 as the author's
/// member index, or as this device's own writer for none, and place `1 + m` as member `m`'s.
pub(super) fn unspell(ops: &mut [Op], author: Option<u32>) -> Result<(), StorageError> {
    let mut bad = false;
    for op in ops {
        rename(op, &mut |who| match who {
            Who::Named(0) => author.map_or(Who::OWN, member),
            Who::Named(at) => member(at - 1),
            Who::Index(_) if place(who).is_some() => {
                bad = true;
                who
            }
            Who::Index(_) => who,
        });
    }
    if bad {
        return Err(misspelled());
    }
    Ok(())
}

/// `edits` as a frame of member `me` carries them, and as a held record keeps them, `me` the
/// record's author: `uv(edits) (uv(address) str* u32(places) lp(row))*`, each row spelling its
/// writers against a table of `places` names, its author's places under its writer's tie `own`
/// in a frame and every tie spelled where a store keeps it (none).
pub(super) fn written(
    edits: &[Edited],
    me: u32,
    own: Option<Tie>,
) -> Result<Vec<u8>, StorageError> {
    let mut out = Bytes::new();
    out.count(edits.len());
    for edited in edits {
        out.count(edited.address.len());
        for key in &edited.address {
            out.str(key);
        }
        let (ops, places) = spelled(&edited.ops, me);
        out.u32(places);
        let row = Row { ops };
        let row = match own {
            Some(own) => row.frame(places, own),
            None => row.encode(places, None),
        };
        out.bytes(&row.map_err(crate::fields::engine)?);
    }
    Ok(out.finish())
}

/// The edits [`written`] wrote under `own`, still spelled, each row read against `names`.
pub(super) fn read(
    bytes: &[u8],
    own: Option<Tie>,
    names: &mut Names,
) -> Result<Vec<Edited>, Refusal> {
    let mut reader = Reader::new(bytes);
    let edits = read_from(&mut reader, own, names)?;
    reader.finish()?;
    Ok(edits)
}

/// [`read`] from `reader`: `names` is reset for each row's table, so a reader that keeps one
/// allocates its ties and runs once.
pub(super) fn read_from(
    reader: &mut Reader<'_>,
    own: Option<Tie>,
    names: &mut Names,
) -> Result<Vec<Edited>, Refusal> {
    let n = reader.count()?;
    #[cfg(feature = "counters")]
    let vec = crate::Phase::enter("rows: edits");
    let mut edits = Vec::with_capacity(n.min(reader.rest().len()));
    #[cfg(feature = "counters")]
    drop(vec);
    for _ in 0..n {
        #[cfg(feature = "counters")]
        let addressing = crate::Phase::enter("rows: address");
        let keys = reader.count()?;
        let mut address = Vec::with_capacity(keys.min(reader.rest().len()));
        for _ in 0..keys {
            address.push(reader.str()?);
        }
        #[cfg(feature = "counters")]
        drop(addressing);
        #[cfg(feature = "counters")]
        let resetting = crate::Phase::enter("rows: names");
        names.reset(reader.u32()?, own);
        #[cfg(feature = "counters")]
        drop(resetting);
        let ops = Row::read(reader.slice()?, names)?.ops;
        edits.push(Edited { address, ops });
    }
    Ok(edits)
}

/// `ops` with member `place`'s index put as the dictionary's `index`, and whether any named it.
pub(super) fn indexed(ops: &mut [Op], place: u32, index: u32) -> bool {
    let from = member(place);
    let mut renamed = false;
    for op in ops {
        rename(op, &mut |who| {
            if who == from {
                renamed = true;
                Who::Index(index)
            } else {
                who
            }
        });
    }
    renamed
}

/// `edits` with member `place`'s index put as the dictionary's `index`, as its author pushes them
/// once a status named it (docs/spec/sync/peers.yaml, Indexed).
pub fn reindexed(edits: &mut [Edited], place: u32, index: u32) {
    for edited in edits {
        indexed(&mut edited.ops, place, index);
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn misspelled() -> StorageError {
    StorageError::Invariant("a frame's row names a member by index".to_owned())
}

/// `op` with every writer it names put through `who`: each key's authors and each item's.
pub(super) fn rename(op: &mut Op, who: &mut dyn FnMut(Who) -> Who) {
    let mut id =
        |id: &mut ItemId| id.author = Author::new(who(id.author.who()), id.author.minter());
    match op {
        Op::Insert { spans, .. } | Op::Delete { spans } | Op::Mark { spans, .. } => {
            for span in spans {
                run(span, &mut id);
            }
        }
        Op::Put { spans, items } => {
            for span in spans {
                run(span, &mut id);
            }
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Nest {
            parent,
            spans,
            items,
        } => {
            parent.iter_mut().for_each(&mut id);
            for span in spans {
                run(span, &mut id);
            }
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Drop { id: item } | Op::Set { id: item, .. } => id(item),
        Op::Move { id: item, span } => {
            id(item);
            run(span, &mut id);
        }
        Op::Hang {
            id: item,
            parent,
            span,
        } => {
            id(item);
            parent.iter_mut().for_each(&mut id);
            run(span, &mut id);
        }
        Op::Keyed { item, .. } => item.iter_mut().for_each(&mut id),
        Op::Ahead(inner) => rename(inner, who),
    }
}

/// `op` with every place its own writer's name (`Who::OWN`) holds put under tie `to`, and whether
/// one moved: the name always stands for the writer the device writes under, a rotation's fresh
/// one too (docs/spec/sync/reclaim.yaml, Rotate). An item's id carries no tie.
pub(super) fn retie(op: &mut Op, to: Tie) -> bool {
    let own = |element: &El| {
        element
            .author()
            .is_some_and(|author| author.who() == Who::OWN && element.tie() != Some(to))
    };
    let spans = match op {
        Op::Insert { spans, .. }
        | Op::Delete { spans }
        | Op::Mark { spans, .. }
        | Op::Put { spans, .. }
        | Op::Nest { spans, .. } => spans.as_mut_slice(),
        Op::Move { span, .. } | Op::Hang { span, .. } => std::slice::from_mut(span),
        Op::Drop { .. } | Op::Set { .. } | Op::Keyed { .. } => &mut [],
        Op::Ahead(inner) => return retie(inner, to),
    };
    let mut moved = false;
    for span in spans {
        if !span.run.iter().any(own) {
            continue;
        }
        moved = true;
        span.run = span
            .run
            .iter()
            .map(|element| match element.part() {
                Part::At(position, author, _) if own(element) => El::at(position, author, to),
                _ => element.clone(),
            })
            .collect();
    }
    moved
}

/// `span`'s run with each author put through `who`, by way of an item id's author.
fn run(span: &mut Span, who: &mut dyn FnMut(&mut ItemId)) {
    let mut renamed = |author: &Author| {
        let mut id = ItemId {
            author: *author,
            counter: 0,
        };
        who(&mut id);
        id.author
    };
    let mut changed = false;
    for element in span.run.iter() {
        if let Some(author) = element.author() {
            changed |= renamed(&author) != author;
        }
    }
    if !changed {
        return;
    }
    let run: Run = span
        .run
        .iter()
        .map(|element| match element.author() {
            Some(author) => element.named(renamed(&author).who()),
            None => element.clone(),
        })
        .collect();
    span.run = run;
}
