//! docs/spec/fields/log.yaml

use sequence::Writer;
use sequence::fold::{Frontier, Row};

use crate::keyspace::fields::{FieldPlace, Place};

pub(super) fn known_covers(known: &Frontier, row: &Row) -> bool {
    row.frontier
        .entries()
        .iter()
        .all(|(writer, counter)| *writer == row.writer || known.get(writer) >= *counter)
}

pub(super) fn view(base: &Frontier, writer: Writer, counter: u64) -> Frontier {
    let mut named: Vec<_> = base
        .entries()
        .iter()
        .filter(|(other, _)| *other != writer)
        .copied()
        .collect();
    if counter > 0 {
        named.push((writer, counter));
    }
    Frontier::new(named)
}

pub(super) fn local_place(place: &FieldPlace) -> FieldPlace {
    (
        place.0.clone(),
        place.1.clone(),
        format!("{}\u{0}", place.2),
    )
}

pub(super) fn at_place<'a>(identity: &'a str, place: &'a FieldPlace) -> Place<'a> {
    Place {
        identity,
        table: &place.0,
        row: &place.1,
        field: &place.2,
    }
}
