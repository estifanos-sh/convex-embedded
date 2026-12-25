//! The `mapped` group: how often a landing resolves a row's hosted id (docs/spec/principles.yaml,
//! Cost; docs/spec/storage/ids.md, First).
//!
//! - `page`: a watched page answered whole with `n` and `10n` new roomed rows. Gated: each row's
//!   hosted id resolved at most once in each of the two transactions the answer takes, its held
//!   write and the read naming its rows' fields. And each row's id record written once, its mapping
//!   and its head together. And the transactions the answer opens, at most as many at `10n` as at
//!   `n`: the rows' fields are taken up in one read (docs/spec/sync/remote.yaml, Transited).
//! - `own`: a page of `n` and `10n` new rows, each filed under its lineage and naming itself by its
//!   hosted id in a `v.id` field. Gated: each id record written once, and every row's document
//!   names the row by its lineage (docs/spec/storage/ids.md, Reached). The same page carrying each
//!   row twice is refused before it writes.
//! - `room`: `n` rows a page landed, then landed again through a seated room with one cell each
//!   and with ten. Gated: the room's landing resolves each row's id at most once, whatever its
//!   cells.
//! - `shared`: one page of two rows naming one lineage, carried in each order over a store holding
//!   neither row and one holding the first. Gated: the lineage is the first carried row's whole, and
//!   the other row stands whole under its own hosted id.
//! - `membered`: a page of `n` and `10n` new rows landed, each row then rewritten, and the page let
//!   go of. Gated: the entries each writes of the page's membership, a row at most two, one and two
//!   (docs/spec/storage/layout.md, Memberships).
//! - `reread`: a page of `n` and `10n` rows landed over each state a device can hold a row in
//!   before it lands ([`Before`]). Gated: every row reads as that state leaves it, and each row
//!   added costs the store reads its state needs ([`Before::reads`]). The same page landed again
//!   with a room mark on each row. Gated: a mark adds one read, the record it is written into, the
//!   page's marks one, their count, and a room seated after the landing reads it under the id the
//!   store files the row by (docs/spec/sync/peers.yaml, Landed).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::driver::{
    Deployment, entries, entries_under, laid, queued, roomed_answer, store, watching,
};
use crate::fixture::{convex_id, device, minted};
use value::{Object, Value};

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
/// lookups, id-record writes and transactions the answer made.
fn paged(dir: &Path, name: &str, n: usize) -> Result<(Deployment, Vec<String>, [u64; 3]), String> {
    let mut deployment = watching(dir, name, 1, None)?;
    let (query, id) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let ids: Vec<String> = (1..=n).map(convex_id).collect();
    let query_set = deployment.version.0;
    let counts = || [hosted(), filed(), storage::COMMITS.load(Ordering::Relaxed)];
    let answer = roomed_answer(&id, &ids, n, "g")?;
    let before = counts();
    deployment.transition(query_set, &[(query, answer)]);
    deployment.drain()?;
    let after = counts();
    let made = std::array::from_fn(|at| after[at] - before[at]);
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
            r#"{{"changes":[[{puts}]],"files":[],"result":{{"page":[{skeleton}],"isDone":true,"continueCursor":"c"}},"resultRows":[{rows}],"upTo":1}}"#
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
/// (docs/spec/sync/peers.yaml, Housed).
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
    let units: Vec<storage::room::Unit> =
        vec![(String::new(), sequence::room::Marks::default(), unit(cells))];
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

/// The store entries `work` reads, ranges and writes in the tables a page's membership and prints
/// are held in, and in every table.
fn moved(
    work: &mut dyn FnMut() -> Result<(), storage::StorageError>,
) -> Result<[[u64; 3]; 2], String> {
    let touched = storage::operated(work).map_err(|error| error.to_string())?;
    let mut sums = [[0; 3]; 2];
    for (label, [read, wrote, ranged]) in &touched {
        let paged = label.starts_with("Memberships") || label.starts_with("RemoteHeld");
        for sum in sums.iter_mut().take(1 + usize::from(paged)) {
            for (sum, count) in sum.iter_mut().zip([read, ranged, wrote]) {
                *sum += count;
            }
        }
    }
    let [every, paged] = sums;
    Ok([paged, every])
}

/// A page of `n` new rows landing, each row then rewritten by something other than an answer, and
/// the page let go of (docs/spec/storage/layout.md, Memberships): what [`moved`] counts of each.
fn members(dir: &Path, n: usize) -> Result<[[[u64; 3]; 2]; 3], String> {
    let failed = |error: storage::StorageError| error.to_string();
    let mut deployment = entries(dir, &format!("mapped-members-{n}"), 1, None)?;
    deployment.drain()?;
    let (query, id) = deployment
        .watching
        .last()
        .cloned()
        .ok_or("no page is watched")?;
    let ids: Vec<String> = (1..=n).map(convex_id).collect();
    let query_set = deployment.version.0;
    let answer = [(query, roomed_answer(&id, &ids, n, "g")?)];
    let mut drained = Ok(());
    let landed = moved(&mut || {
        deployment.transition(query_set, &answer);
        drained = deployment.drain();
        Ok(())
    })?;
    drained?;
    let store = &deployment.store;
    let rewritten = moved(&mut || {
        for id in &ids {
            store.fields().unprint(TABLE, id)?;
        }
        Ok(())
    })?;
    let pages = store.remote().subscription().list().map_err(failed)?;
    let closed = moved(&mut || {
        for page in &pages {
            store.remote().subscription().delete(page)?;
        }
        Ok(())
    })?;
    Ok([landed, rewritten, closed])
}

/// What the device holds of a row before a page lands it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Before {
    /// Nothing, and the row names no lineage.
    Hosted,
    /// Nothing, and the row names its lineage.
    Minted,
    /// A page landed it and let it go (docs/spec/sync/pages.yaml, Release).
    LetGo,
    /// Its own insert, still queued (docs/spec/sync/pages.yaml, Echo).
    Own,
    /// A room frame placed it, no mapping filed (docs/spec/sync/peers.yaml, Overlaid).
    Placed,
}

impl Before {
    const ALL: [Self; 5] = [
        Self::Hosted,
        Self::Minted,
        Self::LetGo,
        Self::Own,
        Self::Placed,
    ];

    fn id(self, at: usize) -> String {
        if self == Self::Hosted {
            convex_id(at)
        } else {
            minted(TABLE, at)
        }
    }

    /// The entries and ranges a row's landing reads: its pending edit, its document, its granted
    /// field, the other pages' prints of it, its page's files of it and its id record, once each
    /// where it names no lineage. A lineage adds its own id record, looked up for its pair and
    /// again as the row lands, and a row a page let go of its hosted id's pointer to it and the
    /// record its head is written into. An own insert's landing keeps its document unread, and
    /// files the pair, the landed copy and the grant its queued write waits on.
    const fn reads(self) -> u64 {
        match self {
            Self::Hosted => 7,
            Self::Minted | Self::LetGo | Self::Placed => 9,
            Self::Own => 14,
        }
    }

    /// The `title` the row shows once a page landed it as `landed`: an own insert keeps its own
    /// row, which has none.
    fn shows(self) -> Option<&'static str> {
        (self != Self::Own).then_some("landed")
    }
}

fn titled(title: &str) -> Value {
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert("title", Value::String(title.to_owned()));
    Value::Object(row)
}

/// One page of the rows `0..n`, each granting its field and holding no file.
fn listing(before: Before, n: usize, clock: i64) -> storage::RemotePageWrite {
    let member = |at| storage::RemoteMember {
        table: TABLE.to_owned(),
        server_document_id: convex_id(at),
    };
    let ids = (0..n).map(convex_id).collect::<Vec<_>>();
    let plain = format!("{clock:064x}");
    storage::RemotePageWrite {
        subscription: "s".to_owned(),
        members: storage::Membership::whole(ids.iter().map(|id| (TABLE, &**id, &*plain))),
        projections: (0..n)
            .map(|at| storage::AuthoritativeRow {
                pairs: storage::Packed::default(),
                table: TABLE.to_owned(),
                local_document_id: (before != Before::Hosted).then(|| minted(TABLE, at)),
                server_document_id: convex_id(at),
                plain_hash: plain.clone(),
                row: Some(value::Shared::from(&titled("landed"))),
                logical_clock: Some(clock),
                received_time: 1,
            })
            .collect(),
        holdings: (0..n)
            .map(|at| storage::PageRow {
                member: member(at),
                grants: vec![("body".to_owned(), "cap".to_owned(), 1)],
            })
            .collect(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
        carried: Vec::new(),
    }
}

/// The rows `0..n` as a room frame places each whole, under its lineage.
fn frames(store: &storage::EmbeddedStore, n: usize) -> Result<(), String> {
    let renders = (0..n)
        .map(|at| storage::room::Render {
            whose: storage::room::Whose::Foreign,
            standing: false,
            table: TABLE.to_owned(),
            row: minted(TABLE, at),
            id: minted(TABLE, at),
            cells: vec![(
                String::new(),
                storage::room::Shown::Value(Some(titled("placed"))),
            )],
        })
        .collect::<Vec<_>>();
    let me = sequence::room::Author {
        account: 1,
        device: 1,
    };
    let scope = sequence::room::Scope::Audience {
        audience: "room".to_owned(),
    };
    let handle = store.rooms().seat(storage::room::Room::new(me, scope));
    let rendered = store
        .rooms()
        .event(|event| event.order((handle, "room"), |order| order.facts.render(&renders)))
        .map_err(|error| error.to_string())?;
    store.rooms().close(handle);
    rendered
        .map(drop)
        .ok_or_else(|| "the frames placed no row".to_owned())
}

/// One mark on each of the rows `0..n`, as a page's answer carries them.
fn marks(n: usize) -> storage::room::LandedUnits {
    let author = sequence::room::Author {
        account: 1,
        device: 1,
    };
    let mut marks = sequence::room::Marks::default();
    marks.take(
        &sequence::room::Scope::Audience {
            audience: "room".to_owned(),
        },
        author,
        1,
    );
    let landing = storage::room::UnitLanded {
        ts: Some(2),
        marks,
        cells: vec![("title".to_owned(), None)],
        minted: Vec::new(),
    };
    (0..n)
        .map(|at| {
            (
                TABLE.to_owned(),
                convex_id(at),
                vec![(String::new(), landing.clone())],
            )
        })
        .collect()
}

/// How many of the rows `0..n` a room seated now reads a landed mark of, by the id each is filed
/// under.
fn found(store: &storage::EmbeddedStore, n: usize, before: Before) -> Result<u64, String> {
    let me = sequence::room::Author {
        account: 1,
        device: 1,
    };
    let scope = sequence::room::Scope::Audience {
        audience: "room".to_owned(),
    };
    let handle = store.rooms().seat(storage::room::Room::new(me, scope));
    let mut found = 0;
    store
        .rooms()
        .event(|event| {
            event.order((handle, "room"), |order| {
                found = (0..n)
                    .filter(|at| order.facts.landed(TABLE, &before.id(*at), "").is_some())
                    .count();
            })
        })
        .map_err(|error| error.to_string())?;
    store.rooms().close(handle);
    Ok(found as u64)
}

/// The store entries and ranges a page's landing of `n` rows reads, each carrying a room mark where
/// `marked`, how many of the rows then read as `before` leaves them, and how many a room reads a
/// mark of.
fn reread(dir: &Path, n: usize, before: Before, marked: bool) -> Result<(u64, u64, u64), String> {
    let name = format!("mapped-reread-{before:?}-{n}-{marked}");
    let failed = |error: storage::StorageError| error.to_string();
    let store = if before == Before::Own {
        let (store, _) = store(dir, &name)?;
        queued(&store, &device::schema(), (n, 0, 0))?;
        store
    } else {
        laid(dir, &name)?.0
    };
    match before {
        Before::LetGo => {
            store
                .remote()
                .page()
                .write(listing(before, n, 1))
                .map_err(failed)?;
            store.remote().subscription().delete("s").map_err(failed)?;
        }
        Before::Placed => frames(&store, n)?,
        Before::Hosted | Before::Minted | Before::Own => {}
    }
    let mut page = listing(before, n, 2);
    if marked {
        page.landed = marks(n);
    }
    let touched =
        storage::operated(&mut || store.remote().page().write(&page).map(drop)).map_err(failed)?;
    let title = |row: Option<Value>| {
        row.as_ref()
            .and_then(|row| row.get("title"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let mut right = 0;
    for at in 0..n {
        let id = before.id(at);
        let shown = title(store.doc().image(TABLE, &id).map_err(failed)?);
        let kept = title(store.remote().doc().base(TABLE, &id).map_err(failed)?);
        let roomed = store.remote().doc().rendered(TABLE, &id).map_err(failed)?;
        right += u64::from(
            shown.as_deref() == before.shows()
                && kept.as_deref() == Some("landed")
                && roomed == (before == Before::Placed),
        );
    }
    let read = touched
        .values()
        .map(|[read, _, ranged]| read + ranged)
        .sum();
    Ok((read, right, found(&store, n, before)?))
}

/// One page of two rows naming one lineage, carried in each order over a store that holds neither
/// and over one that holds the first: the landings after which the lineage's document, its landed
/// copy and the hosted id it is named by are all the first carried row's, and those of the other
/// row's hosted id all its own (docs/spec/storage/ids.md, First).
fn shared(dir: &Path) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let lineage = minted(TABLE, 1);
    let ids = [convex_id(1), convex_id(2)];
    let page = |rows: &[usize], clock: i64| {
        let mut page = listing(Before::Hosted, rows.len(), clock);
        let plain = |row: usize| format!("{:064x}", 2 * clock + i64::from(row == 0));
        page.members = storage::Membership::whole(rows.iter().map(|row| {
            (
                TABLE,
                &*ids[*row],
                if *row == 0 { "first" } else { "second" },
            )
        }));
        for (at, row) in rows.iter().enumerate() {
            let member = storage::RemoteMember {
                table: TABLE.to_owned(),
                server_document_id: ids[*row].clone(),
            };
            page.projections[at] = storage::AuthoritativeRow {
                pairs: storage::Packed::default(),
                local_document_id: Some(lineage.clone()),
                server_document_id: ids[*row].clone(),
                plain_hash: plain(*row),
                row: Some(value::Shared::from(&titled(&ids[*row]))),
                ..page.projections[at].clone()
            };
            page.holdings[at].member = member;
        }
        page
    };
    let mut right = 0;
    for order in [[0, 1], [1, 0]] {
        for held in [false, true] {
            let store = laid(dir, &format!("mapped-shared-{}-{held}", order[0]))?.0;
            if held {
                store
                    .remote()
                    .page()
                    .write(page(&order[..1], 1))
                    .map_err(failed)?;
            }
            store
                .remote()
                .page()
                .write(page(&order, 2))
                .map_err(failed)?;
            let whole = |name: &str, row: usize| {
                let hosted = ids[row].as_str();
                let titled = |image: Option<Value>| {
                    image
                        .as_ref()
                        .and_then(|image| image.get("title"))
                        .and_then(Value::as_str)
                        == Some(hosted)
                };
                Ok::<_, String>(
                    titled(store.doc().image(TABLE, name).map_err(failed)?)
                        && titled(store.remote().doc().base(TABLE, name).map_err(failed)?)
                        && store.fields().hosted(TABLE, name).map_err(failed)? == hosted,
                )
            };
            right += u64::from(whole(&lineage, order[0])? && whole(&ids[order[1]], order[1])?);
        }
    }
    Ok(right)
}

/// What a page's membership costs to land, to rewrite row by row and to let go of, a row.
fn membered(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    let counts = [members(dir, 1)?, members(dir, n)?, members(dir, 10 * n)?];
    for (at, (moves, most)) in [
        ("a page's landing of new rows", 2),
        ("a rewrite of each row of a page", 1),
        ("a page let go of", 2),
    ]
    .into_iter()
    .enumerate()
    {
        for (rows, counts) in [1, n, 10 * n].into_iter().zip(&counts) {
            let [paged, every] =
                counts[at].map(|counts| counts.map(|count| count.to_string()).join(", "));
            println!(
                "mapped: {moves}, {rows} rows: [entries read, ranges, entries written] {paged} of its membership, {every} of every table"
            );
        }
        let [_, [[_, _, small], _], [[_, _, large], _]] = counts.map(|counts| counts[at]);
        let fixed = counts[0][at][0][2];
        held &= line(
            &format!("mapped: {moves} writes its membership"),
            "entries written past one row's",
            (n as u64, 10 * n as u64),
            (small.saturating_sub(fixed), large.saturating_sub(fixed)),
            &format!("<= {most} a row"),
            small.saturating_sub(fixed) <= most * n as u64
                && large.saturating_sub(fixed) <= 10 * most * n as u64,
        );
    }
    Ok(held)
}

fn landed_reads(dir: &Path, n: usize) -> Result<bool, String> {
    let mut held = true;
    for before in Before::ALL {
        let ((small, right, _), (large, all, _)) = (
            reread(dir, n, before, false)?,
            reread(dir, 10 * n, before, false)?,
        );
        held &= line(
            &format!("mapped: a page's landing of rows held as {before:?} reads as it leaves them"),
            "rows",
            (n as u64, 10 * n as u64),
            (right, all),
            "every row",
            right == n as u64 && all == 10 * n as u64,
        );
        let most = before.reads();
        held &= line(
            &format!("mapped: a page's landing of rows held as {before:?}, each row added"),
            "store entries and ranges read",
            (n as u64, 10 * n as u64),
            (small, large),
            &format!("<= {most} a row added"),
            large - small <= most * 9 * n as u64,
        );
        let (marked, _, found) = reread(dir, n, before, true)?;
        held &= line(
            &format!("mapped: a page's landing of {n} rows held as {before:?}, bare and marked"),
            "store entries and ranges read",
            (0, n as u64),
            (small, marked),
            "<= one a marked row more, and one a page",
            marked.saturating_sub(small) <= n as u64 + 1,
        );
        held &= line(
            &format!(
                "mapped: a room seated after a landing of rows held as {before:?} reads their marks"
            ),
            "rows",
            (n as u64, n as u64),
            (found, found),
            "every row",
            found == n as u64,
        );
    }
    Ok(held)
}

pub(super) fn mapped(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (_, _, [small, few, opened]) = paged(dir, "mapped-page-n", n)?;
    let (_, _, [large, many, all]) = paged(dir, "mapped-page-10n", 10 * n)?;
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
    held &= line(
        "mapped: a page's landing of new rows takes up their fields",
        "transactions",
        (n as u64, 10 * n as u64),
        (opened, all),
        "<= 1x",
        all <= opened,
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
    let right = shared(dir)?;
    held &= line(
        "mapped: a page of two rows naming one lineage, each order, one held before or none",
        "landings leaving each row whole, the lineage the first carried row's",
        (4, 4),
        (right, right),
        "4",
        right == 4,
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
    held &= membered(dir, n)?;
    held &= landed_reads(dir, n)?;
    Ok(held)
}
