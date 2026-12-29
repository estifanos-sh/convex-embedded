//! docs/spec/sync/peers.yaml, Landed; docs/spec/queries.yaml, Together

use sequence::room::{Marks, Reference};
use storage::room::{Unit, UnitLanded};
use value::{Reader, Refusal};

/// docs/spec/sync/link.yaml, Framed; docs/spec/sync/pages.yaml, Lean
pub fn units<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str, &'a [u8])>,
) -> Result<Vec<(String, String, Vec<Unit>)>, Refusal> {
    rows.into_iter()
        .map(|(table, row, bytes)| {
            let mut input = Reader::new(bytes);
            let held = input.count()?;
            let mut units = Vec::new();
            for _ in 0..held {
                let unit = input.str()?;
                let marks = Marks::read(&mut Reader::new(input.slice()?))?;
                let mut sources = Reader::new(input.slice()?);
                let kept = sources.count()?;
                let references = (0..kept)
                    .map(|_| Reference::read(&mut sources))
                    .collect::<Result<Vec<_>, Refusal>>()?;
                let cells = input.count()?;
                let cells = (0..cells)
                    .map(|_| {
                        let name = input.str()?;
                        // docs/spec/sync/peers.yaml, Landed
                        let at = usize::try_from(input.u32()?).unwrap_or(usize::MAX);
                        Ok((name, references.get(at).copied()))
                    })
                    .collect::<Result<Vec<_>, Refusal>>()?;
                units.push((unit, marks, cells));
            }
            input.finish()?;
            Ok((table.to_owned(), row.to_owned(), units))
        })
        .collect()
}

/// docs/spec/sync/peers.yaml, Landed
pub fn landed<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str, &'a [u8])>,
    ts: Option<i64>,
) -> Result<storage::room::LandedUnits, Refusal> {
    Ok(units(rows)?
        .into_iter()
        .map(|(table, row, units)| {
            let units = units
                .into_iter()
                .map(|(unit, marks, cells)| {
                    let cells = cells
                        .into_iter()
                        .map(|(name, source)| (name, source.map(|reference| (reference, 0))))
                        .collect();
                    let landing = UnitLanded {
                        ts,
                        marks,
                        cells,
                        minted: Vec::new(),
                    };
                    (unit, landing)
                })
                .collect();
            (table, row, units)
        })
        .collect())
}
