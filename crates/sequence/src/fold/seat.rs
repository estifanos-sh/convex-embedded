use rustc_hash::FxHashMap;

use crate::id::Id;

use super::row::Side;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placed {
    pub id: Id,
    pub anchor: Option<Id>,
    pub side: Side,
}

/// docs/spec/fields/conflicts.yaml, Seat
#[must_use]
pub fn seat(between: &[Placed], anchor: Option<&Id>, side: Side, id: &Id) -> Option<usize> {
    let index: FxHashMap<Id, usize> = (0..)
        .zip(between)
        .map(|(at, placed)| (placed.id, at))
        .collect();
    let at = match anchor {
        Some(anchor) => Some(*index.get(anchor)?),
        None => None,
    };
    let sibling = |placed: &Placed| placed.anchor.as_ref() == anchor && placed.side == side;
    let mut owner: Vec<Option<Option<usize>>> = vec![None; between.len()];
    let mut chain = Vec::new();
    for start in 0..between.len() {
        let mut node = Some(start);
        let found = loop {
            let Some(at) = node else {
                break None;
            };
            if let Some(known) = owner[at] {
                break known;
            }
            chain.push(at);
            if sibling(&between[at]) {
                break Some(at);
            }
            node = between[at]
                .anchor
                .as_ref()
                .and_then(|parent| index.get(parent).copied());
        };
        for at in &chain {
            owner[*at] = Some(found);
        }
        chain.clear();
    }
    let mut last = None;
    for (at, held) in owner.iter().enumerate() {
        let Some(Some(top)) = held else {
            continue;
        };
        if between[*top].id > *id {
            return Some(at);
        }
        last = Some(at);
    }
    Some(match (side, last) {
        (_, Some(last)) if side == Side::Right => last + 1,
        (Side::Left, _) => at?,
        (Side::Right, _) => at.map_or(0, |at| at + 1),
    })
}
