//! The `mapped` group: how often a landing resolves a row's hosted id (docs/spec/principles.yaml,
//! Cost; docs/spec/storage/ids.md, First).
//!
//! - `page`: a watched page answered whole with `n` and `10n` new roomed rows. Gated: each row's
//!   hosted id resolved at most once in each of the two transactions the answer takes, its held
//!   write and the read naming its rows' fields. And each row's id record written once, its mapping
//!   and its head together.
//! - `own`: a page of `n` and `10n` new rows, each filed under its lineage and naming itself by its
//!   hosted id in a `v.id` field. Gated: each id record written once, and every row's document
//!   names the row by its lineage (docs/spec/storage/ids.md, Reached). The same page carrying each
//!   row twice is refused before it writes.
//! - `room`: `n` rows a page landed, then landed again through a seated room with one cell each
//!   and with ten. Gated: the room's landing resolves each row's id at most once, whatever its
//!   cells.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::driver::{Deployment, entries_under, roomed_answer, watching};
use crate::fixture::{convex_id, device, minted};
use value::Value;

const TABLE: &str = "notes";

fn line(
    name: &str,
    unit: &str,
    sizes: (u64, u64),
    counts: (u64, u64),
    bound: &str,
    pass: bool,
) -> bool {
    println!(
        "{}",
        super::gate("driver", name, unit, sizes, counts, bound, pass)
    );
    pass
}

fn hosted() -> u64 {
    storage::HOSTED.load(Ordering::Relaxed)
}

fn filed() -> u64 {
    storage::FILED.load(Ordering::Relaxed)
}

/// A watched page answered with `n` new roomed rows: the driver, the rows' ids, and the hosted-id
/// lookups and id-record writes the answer's held write made.
fn paged(dir: &Path, name: &str, n: usize) -> Result<(Deployment, Vec<String>, [u64; 2]), String> {
    let mut deployment = watching(dir, name, 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let ids: Vec<String> = (1..=n).map(convex_id).collect();
    let query_set = deployment.version.0;
    let before = [hosted(), filed()];
    deployment.transition(query_set, &[(query, roomed_answer(&id, &ids, n, "g"))]);
    deployment.drain()?;
    let made = [hosted() - before[0], filed() - before[1]];
    if deployment.driver.rooms().len() != n {
        return Err("the answer did not hand every roomed row".to_owned());
    }
    Ok((deployment, ids, made))
}

/// A page of `n` new rows, each naming itself and carried `times` times: the id-record writes of
/// its landing, and how many rows' documents name the row by its lineage.
fn own(dir: &Path, n: usize, times: usize) -> Result<[u64; 2], String> {
    let mut schema = device::schema();
    for table in &mut schema.tables {
        Arc::make_mut(table).document = Some(
            r#"{"type":"object","value":{"parent":{"fieldType":{"type":"id","tableName":"notes"},"optional":false}}}"#
                .to_owned(),
        );
    }
    let mut deployment = entries_under(dir, &format!("mapped-own-{n}-{times}"), 1, None, &schema)?;
    let puts = (0..times * n)
        .map(|put| {
            let at = put % n + 1;
            let (row, lineage) = (convex_id(at), minted(TABLE, at));
            format!(
                r#"{{"table":"notes","rowId":"{row}","lineage":"{lineage}","fields":{{"parent":"{row}"}}}}"#
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let rows = (1..=n)
        .map(|at| {
            let row = convex_id(at);
            format!(
                r#"{{"path":"/page/{}","table":"notes","rowId":"{row}"}}"#,
                at - 1
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let skeleton = vec!["null"; n].join(",");
    deployment.hold_page(
        0,
        &format!(
            r#"{{"changes":[[{puts}]],"files":[],"result":{{"page":[{skeleton}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}],"resultHash":"h","upTo":1}}"#
        ),
    );
    let before = filed();
    deployment.drain()?;
    let writes = filed() - before;
    let mut named = 0;
    for at in 1..=n {
        let id = minted(TABLE, at);
        let image = deployment
            .store
            .doc()
            .image(TABLE, &id)
            .map_err(|error| error.to_string())?;
        let parent = image.as_ref().and_then(|image| image.get("parent"));
        named += u64::from(parent.and_then(Value::as_str) == Some(id.as_str()));
    }
    Ok([writes, named])
}

/// A plain unit of `cells` cells, none sourced, as a page's `units` carries it
/// (docs/spec/sync/peers.yaml, Ranked).
fn unit(cells: usize) -> Vec<(String, Option<sequence::room::Reference>)> {
    (0..cells).map(|cell| (format!("c{cell}"), None)).collect()
}

/// The hosted-id lookups a seated room's landing of `n` paged rows makes, each row a plain unit of
/// `cells` cells.
fn roomed(dir: &Path, n: usize, cells: usize) -> Result<u64, String> {
    let (deployment, ids, _) = paged(dir, &format!("mapped-room-{cells}"), n)?;
    let store = &deployment.store;
    let me = sequence::room::Author {
        account: 1,
        device: 1,
    };
    let scope = sequence::room::Scope::Audience {
        audience: "room".to_owned(),
    };
    let handle = store.rooms().seat(storage::room::Room::new(me, scope));
    let units: Vec<storage::room::Unit> = vec![(
        String::new(),
        sequence::room::Marks::default(),
        unit(cells),
        None,
    )];
    let rows: Vec<(&str, &str, &[storage::room::Unit])> = ids
        .iter()
        .map(|id| (TABLE, id.as_str(), units.as_slice()))
        .collect();
    let before = hosted();
    store
        .rooms()
        .event(|event| event.order((handle, "room"), |order| drop(order.land(&rows))))
        .map_err(|error| error.to_string())?;
    let lookups = hosted() - before;
    store.rooms().close(handle);
    Ok(lookups)
}

pub(super) fn mapped(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (_, _, [small, few]) = paged(dir, "mapped-page-n", n)?;
    let (_, _, [large, many]) = paged(dir, "mapped-page-10n", 10 * n)?;
    let mut held = line(
        "mapped: a page's held write of new roomed rows",
        "hosted-id lookups",
        (n as u64, 10 * n as u64),
        (small, large),
        "<= two a row, one a transaction",
        small <= 2 * n as u64 && large <= 20 * n as u64,
    );
    held &= line(
        "mapped: a page's landing of new rows files each id record",
        "id-record writes",
        (n as u64, 10 * n as u64),
        (few, many),
        "<= one a row",
        few <= n as u64 && many <= 10 * n as u64,
    );
    let [[few, named], [many, all]] = [own(dir, n, 1)?, own(dir, 10 * n, 1)?];
    held &= line(
        "mapped: a page's landing of new rows each naming itself files each id record",
        "id-record writes",
        (n as u64, 10 * n as u64),
        (few, many),
        "<= one a row",
        few <= n as u64 && many <= 10 * n as u64,
    );
    held &= line(
        "mapped: a landed row naming itself by its hosted id names its lineage",
        "rows",
        (n as u64, 10 * n as u64),
        (named, all),
        "every row",
        named == n as u64 && all == 10 * n as u64,
    );
    let [[few, named], [many, all]] = [own(dir, n, 2)?, own(dir, 10 * n, 2)?];
    held &= line(
        "mapped: a page carrying each new row twice is refused whole",
        "id-record writes and documents",
        (n as u64, 10 * n as u64),
        (few + named, many + all),
        "0",
        few + named + many + all == 0,
    );
    let (one, ten) = (roomed(dir, n, 1)?, roomed(dir, n, 10)?);
    held &= line(
        "mapped: a room's landing of paged rows, one cell a row and ten",
        "hosted-id lookups",
        (1, 10),
        (one, ten),
        &format!("<= {n}, one a row"),
        one <= n as u64 && ten <= n as u64,
    );
    Ok(held)
}
