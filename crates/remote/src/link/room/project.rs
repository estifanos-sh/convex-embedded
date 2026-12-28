//! docs/spec/sync/peers.yaml, Projected, Departed

use std::collections::{BTreeMap, BTreeSet};

use storage::Writes;
use storage::push::{HeldRow, Image, Push};
use storage::room::{Copied, Effect, Event, Framed as Cut, Order, Projection, Wrote};
use value::Value;

use super::draft::{Delta, Draft};
use super::{Motion, Moved, Named, Stream};

/// docs/spec/sync/peers.yaml, Projected
pub type Ours<'a> =
    dyn Fn(usize, &str, &str, Option<&Value>) -> Result<bool, storage::StorageError> + 'a;

/// docs/spec/sync/peers.yaml, Projected; docs/spec/principles.yaml, Cost
pub type Claims<'a, K> =
    dyn Fn(&str, &str, Option<&Value>) -> Result<BTreeSet<K>, storage::StorageError> + 'a;

/// docs/spec/sync/peers.yaml, Projected, Departed
pub type Stood<'a> = dyn Fn(&str, &str) -> Option<&'a Value> + 'a;

/// docs/spec/sync/peers.yaml, Forked
pub type Framer<'a> =
    dyn FnMut(usize, &mut Draft<'_>, &mut Order<'_, '_>, &[Named]) -> Option<[u8; 32]> + 'a;

/// docs/spec/fields/conflicts.yaml, Framed
pub type Ranker<'a> = dyn FnMut(&str, &[HeldRow], sequence::room::Rank) -> Result<Vec<Cut>, storage::StorageError>
    + 'a;

/// docs/spec/sync/peers.yaml, Projected, Departed
pub fn frames(
    event: &Event<'_, '_>,
    streams: &[&Stream],
    (push, written): (&Push, &Writes),
    (ours, stood): (&Ours<'_>, &Stood<'_>),
    (rank, frame): (&mut Ranker<'_>, &mut Framer<'_>),
) -> Result<(Moved, Vec<Delta>), storage::StorageError> {
    let mut shown = Moved::default();
    let homes = if streams.is_empty() {
        Homes::new()
    } else {
        homes(event, push, stood)?
    };
    let mut streams: Vec<_> = streams.iter().map(|stream| stream.reading()).collect();
    for (at, stream) in streams.iter_mut().enumerate() {
        let ours = |table: &str, row: &str, value: Option<&Value>| ours(at, table, row, value);
        let home = |order: &Order<'_, '_>,
                    table: &str,
                    row: &str|
         -> Result<bool, storage::StorageError> {
            Ok(match homes.get(&(table, row)) {
                Some(Home::Copy(copy)) => {
                    !order.departed(table, row) && ours(table, row, Some(copy))?
                }
                Some(Home::Insert) => order.inserts(table, row),
                None => true,
            })
        };
        let projected = |order: &Order<'_, '_>, held: &[Cut]| {
            Draft::projected(order, (push, written, held), &|table, row, value| {
                Ok(ours(table, row, value)? && home(order, table, row)?)
            })
        };
        let held = if push.held.is_empty() {
            Vec::new()
        } else {
            let (claimed, moved) = stream.read_in(event, |order| {
                if order.room.silenced() {
                    return None;
                }
                let named = match projected(order, &[]) {
                    Ok(named) => named,
                    Err(error) => {
                        order.facts.fail(error);
                        return None;
                    }
                };
                let writes: BTreeSet<(&str, &str, &str)> = named
                    .iter()
                    .map(|write| (&*write.table, &*write.row, &*write.field))
                    .collect();
                let claimed: Vec<HeldRow> = (push.held.iter())
                    .filter(|held| {
                        let row = order.facts.filed(&held.table, &held.row_id);
                        writes.contains(&(&*held.table, &*row, &*held.name))
                    })
                    .cloned()
                    .collect();
                Some((claimed, order.room.next()))
            })?;
            shown.join(moved);
            match claimed {
                Some((claimed, next)) if !claimed.is_empty() => {
                    rank(stream.stream.name(), &claimed, next)?
                }
                _ => Vec::new(),
            }
        };
        let ((), moved) = stream.lend_in(event, |stream, order| {
            let left = |table: &str, row: &str| {
                Ok(homes.contains_key(&(table, row)) && home(order, table, row)?)
            };
            let named = stream
                .departing_rows(order, push, (&ours, &left))
                .and_then(|mut named| {
                    named.extend(projected(order, &held)?);
                    Ok(named)
                });
            match named {
                Ok(named) if !named.is_empty() => {
                    frame(at, stream, order, &named);
                }
                Ok(_) => {}
                Err(error) => order.facts.fail(error),
            }
        })?;
        shown.join(moved);
    }
    Ok((shown, streams.into_iter().map(Draft::finish).collect()))
}

/// docs/spec/sync/peers.yaml, Projected
type Homed<'a> = dyn Fn(&str, &str) -> Result<bool, storage::StorageError> + 'a;

/// docs/spec/sync/peers.yaml, Projected
enum Home {
    Copy(Value),
    Insert,
}

/// docs/spec/sync/peers.yaml, Projected
type Homes<'p> = BTreeMap<(&'p str, &'p str), Home>;

/// docs/spec/sync/peers.yaml, Projected
fn homes<'p>(
    event: &Event<'_, '_>,
    push: &'p Push,
    stood: &Stood<'_>,
) -> Result<Homes<'p>, storage::StorageError> {
    let inserted = push.inserted();
    let mut homes = BTreeMap::new();
    let imaged = push.after_images.iter().map(|image| match image {
        Image::Value { table, row_id, .. } | Image::Deleted { table, row_id } => (table, row_id),
    });
    let fields = push
        .fields
        .iter()
        .map(|field| (&field.table, &field.row_id));
    let held = push.held.iter().map(|held| (&held.table, &held.row_id));
    for (table, row) in imaged.chain(fields).chain(held) {
        let (table, row) = (table.as_str(), row.as_str());
        if inserted.contains(&(table, row)) || homes.contains_key(&(table, row)) {
            continue;
        }
        let home = match event.copied(table, row)? {
            Copied::Absent => Home::Insert,
            Copied::Under(copy) => Home::Copy(copy),
            Copied::Shown => {
                let before = stood(table, row)
                    .or_else(|| event.deleted(table, row))
                    .or_else(|| whole(push, (table, row)));
                let Some(before) = before else { continue };
                Home::Copy(before.clone())
            }
        };
        homes.insert((table, row), home);
    }
    Ok(homes)
}

/// docs/spec/sync/peers.yaml, Projected
fn whole<'p>(push: &'p Push, (table, row): (&str, &str)) -> Option<&'p Value> {
    push.after_images.iter().find_map(|after| match after {
        Image::Value {
            table: at,
            row_id,
            value,
            ..
        } if at == table && row_id == row => Some(value),
        Image::Value { .. } | Image::Deleted { .. } => None,
    })
}

/// docs/spec/sync/peers.yaml, Projected, Departed; docs/spec/principles.yaml, Cost
pub fn concerned<K: Ord>(
    (push, written): (&Push, &storage::Writes),
    claiming: &Claims<'_, K>,
    merges: &dyn Fn(&K, &str) -> bool,
    stood: &Stood<'_>,
) -> Result<BTreeSet<K>, storage::StorageError> {
    let mut rooms = BTreeSet::new();
    for (image, wrote) in push.wrote(written) {
        let (table, row) = image.row();
        let whole = match image {
            Image::Value { value, .. } => Some(value),
            Image::Deleted { .. } => None,
        };
        let homes = claiming(table, row, whole)?;
        if let Wrote::Patched { set, .. } = wrote {
            let whole = match whole {
                Some(Value::Object(whole)) => Some(whole),
                _ => None,
            };
            let moved = match whole {
                Some(whole) if !homes.is_empty() => {
                    let mut kept = whole.clone();
                    for (field, _) in set.iter() {
                        kept.remove(field);
                    }
                    !homes.is_subset(&claiming(table, row, Some(&Value::Object(kept)))?)
                }
                _ => true,
            };
            if moved {
                let left = claiming(table, row, stood(table, row))?;
                rooms
                    .extend(left.into_iter().filter(|room| {
                        whole.is_none() || !homes.is_empty() || merges(room, table)
                    }));
            }
        }
        rooms.extend(homes);
    }
    for (table, row) in push
        .fields
        .iter()
        .map(|field| (&field.table, &field.row_id))
        .chain(push.held.iter().map(|held| (&held.table, &held.row_id)))
    {
        rooms.extend(claiming(table, row, None)?);
    }
    Ok(rooms)
}

impl Draft<'_> {
    fn departing(order: &Order<'_, '_>, table: &str, row: &str) -> Option<Named> {
        (!order.departed(table, row)).then(|| Named {
            table: table.to_owned(),
            row: row.to_owned(),
            field: String::new(),
            own: false,
            effect: Effect::Reset,
            motion: Motion::Depart,
            value: None,
        })
    }

    /// docs/spec/sync/peers.yaml, Projected, Departed
    pub(super) fn departing_rows(
        &self,
        order: &Order<'_, '_>,
        push: &Push,
        (ours, left): (&storage::room::Ours<'_>, &Homed<'_>),
    ) -> Result<Vec<Named>, storage::StorageError> {
        let mut named = Vec::new();
        for image in &push.after_images {
            if let Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
                && self.stream.tables.contains_key(table)
                && !ours(table, row_id, Some(value))?
                && left(table, row_id)?
                && let Some(departing) = Self::departing(order, table, row_id)
            {
                named.push(departing);
            }
        }
        Ok(named)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Projected; docs/spec/storage/ids.md, First
    pub(super) fn stated(order: &Order<'_, '_>, named: &[Named]) -> Vec<Named> {
        named
            .iter()
            .map(|write| Named {
                row: order.facts.filed(&write.table, &write.row).into_owned(),
                ..write.clone()
            })
            .collect()
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Projected
    pub(super) fn projected(
        order: &Order<'_, '_>,
        (push, written, held): Projection<'_>,
        ours: &storage::room::Ours<'_>,
    ) -> Result<Vec<Named>, storage::StorageError> {
        let named = Named::project((push, written, held), ours)?;
        Ok(Self::stated(order, &named))
    }
}
