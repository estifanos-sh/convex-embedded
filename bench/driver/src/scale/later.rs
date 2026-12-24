//! The `later` group: a later page of a list whose cursor names a row waits for the answers its
//! list owed when the wait began, and is refused where none of them ends there
//! (docs/spec/sync/remote.yaml, Opened).
//!
//! - `waited`: `n` and `10n` first pages of one list on the wire beside as many later pages, each
//!   first page landing in a turn of its own at an end no later page wants. Gated: none is refused
//!   before the last lands, each is refused once after it, and what the driver counts of the list
//!   a page grows at most twofold (docs/spec/principles.yaml, Cost).
//! - `chained`: three pages of one list, each later one wanting the end of the one before it.
//!   Gated: each opens as the one before it lands, and none is refused.
//! - `closed`: `n` later pages waiting on one first page, the whole list closed in one scope.
//!   Gated: none is refused.
//! - `reopened`: a later page refused, a first page then landing where it wants. Gated: it opens.
//! - `moved`: a later page refused beside a held page that answers again, its cursor kept and its
//!   last row now the one wanted. Gated: it opens.
//! - `strayed`: a later page opened and landed, the page it continues then answering again at an
//!   earlier row, as one with no journal may. Gated: the later page is asked again or refused, for
//!   the rows between the two are in neither.
//! - `beside`: one turn's answers leaving a page of one list to open alone and a page of another
//!   to refuse, then a third list's page scoped while the page opened is on the wire. Gated: each
//!   is refused in its own turn, waiting for no answer of another list.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input, RemoteCursor, RemoteScope, RemoteSubscription};
use value::{Object, Value};

use super::driver::{Deployment, holding_scope};
use super::halves::{answer, args, cursor, line, new_reads, row, subscription};

/// The page `id` continuing the list after the row `after`.
fn later(id: usize, after: usize) -> Arc<RemoteSubscription> {
    let mut boundary = Object::new();
    boundary.insert("rowId", Value::String(row(after)));
    let id = u32::try_from(id).unwrap_or(u32::MAX);
    Arc::new(RemoteSubscription {
        pull_args: args(id),
        cursor: Some(Box::new(RemoteCursor {
            path: "/paginationOpts/cursor".to_owned(),
            boundary: Value::Object(boundary),
        })),
        ..(*subscription(id, None)).clone()
    })
}

/// The page `id` continuing the list at the deployment's own cursor `sealed`.
fn sealed(id: usize, sealed: &str) -> Arc<RemoteSubscription> {
    let mut page = (*first(id)).clone();
    if let Some(cursor) = page.pull_args.pointer_mut("/paginationOpts/cursor") {
        *cursor = Value::String(sealed.to_owned());
    }
    Arc::new(page)
}

/// `page` as one of the list `n`.
fn of(n: u32, page: &RemoteSubscription) -> Arc<RemoteSubscription> {
    let mut page = page.clone();
    if let Some(list) = page.pull_args.pointer_mut("/n") {
        *list = Value::Float64(f64::from(n));
    }
    Arc::new(page)
}

/// A list's pages on the wire of one deployment.
struct List {
    deployment: Deployment,
    seen: BTreeSet<u64>,
    /// The last read of each page, by its id.
    reads: BTreeMap<usize, u64>,
}

impl List {
    fn open(dir: &Path, name: &str, hold: Vec<Arc<RemoteSubscription>>) -> Result<Self, String> {
        let mut deployment = holding_scope(dir, name, hold)?;
        deployment.withheld = true;
        deployment.drain()?;
        let mut list = Self {
            deployment,
            seen: BTreeSet::new(),
            reads: BTreeMap::new(),
        };
        list.asked();
        Ok(list)
    }

    /// The pages asked since the last look.
    fn asked(&mut self) -> Vec<usize> {
        let mut pages = Vec::new();
        for (query, id, _) in new_reads(&self.deployment, &mut self.seen) {
            let id = usize::try_from(id).unwrap_or(usize::MAX);
            self.reads.insert(id, query);
            pages.push(id);
        }
        pages
    }

    /// Page `id` answered with the row `at`, its cursor `sealed`, and the pages then asked.
    fn land(&mut self, id: usize, at: usize, sealed: &str) -> Result<Vec<usize>, String> {
        self.land_all(&[(id, at, sealed)])
    }

    /// Each page answered as [`Self::land`] answers one, all in one turn.
    fn land_all(&mut self, pages: &[(usize, usize, &str)]) -> Result<Vec<usize>, String> {
        let none = (&BTreeMap::new(), &BTreeSet::new());
        let answers = pages
            .iter()
            .map(|(id, at, sealed)| {
                let query = *self.reads.get(id).ok_or("the page was not asked")?;
                let (page, _) = answer(&[*at], none, (&cursor(sealed, *at), false, None));
                Ok((query, page))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let query_set = self.deployment.version.0;
        self.deployment.transition(query_set, &answers);
        self.deployment.drain()?;
        Ok(self.asked())
    }

    fn scope(
        &mut self,
        hold: Vec<Arc<RemoteSubscription>>,
        leave: Vec<Arc<RemoteSubscription>>,
    ) -> Result<Vec<usize>, String> {
        self.deployment.driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 3,
                command: Command::Scope(RemoteScope { hold, leave }),
            },
        );
        self.deployment.drain()?;
        Ok(self.asked())
    }

    fn refused(&self, id: usize) -> usize {
        let key = format!("notes:list:{id}");
        let refused = &self.deployment.refused;
        refused.iter().filter(|refused| **refused == key).count()
    }
}

fn first(id: usize) -> Arc<RemoteSubscription> {
    subscription(u32::try_from(id).unwrap_or(u32::MAX), None)
}

/// What `n` later pages beside `n` first ones cost: refusals before the last first page lands, the
/// later pages refused once after it, and the looks at their list a page.
fn waited(dir: &Path, n: usize) -> Result<(u64, u64, u64), String> {
    let hold = (0..n)
        .map(first)
        .chain((0..n).map(|at| later(n + at, 100 * n + at)))
        .collect();
    let mut list = List::open(dir, &format!("later-waited-{n}"), hold)?;
    let before = remote::LATER.load(std::sync::atomic::Ordering::Relaxed);
    let mut early = 0;
    for at in 0..n {
        early = list.deployment.refused.len() as u64;
        list.land(at, at, &format!("e{at}"))?;
    }
    let looks = remote::LATER.load(std::sync::atomic::Ordering::Relaxed) - before;
    let once = (n..2 * n).filter(|id| list.refused(*id) == 1).count() as u64;
    Ok((early, once, looks / n as u64))
}

/// Each later page of three opened as the one before it landed, less the refusals.
fn chained(dir: &Path) -> Result<bool, String> {
    let hold = vec![first(0), later(1, 10), later(2, 11)];
    let mut list = List::open(dir, "later-chained", hold)?;
    let second = list.land(0, 10, "a")?;
    let third = list.land(1, 11, "b")?;
    Ok(second.contains(&1)
        && !second.contains(&2)
        && third.contains(&2)
        && list.deployment.refused.is_empty())
}

/// The refusals of `n` later pages closed in one scope with the first page they wait on.
fn closed(dir: &Path, n: usize) -> Result<u64, String> {
    let hold: Vec<_> = std::iter::once(first(0))
        .chain((1..=n).map(|at| later(at, 10 + at)))
        .collect();
    let mut list = List::open(dir, "later-closed", hold.clone())?;
    list.scope(vec![first(n + 1)], hold)?;
    Ok(list.deployment.refused.len() as u64)
}

/// Whether a later page refused while its list owed nothing opens once a first page lands at the
/// row it wants.
fn reopened(dir: &Path) -> Result<bool, String> {
    let mut list = List::open(dir, "later-reopened", vec![later(1, 10)])?;
    let refused = list.refused(1);
    list.scope(vec![first(0)], Vec::new())?;
    Ok(refused == 1 && list.land(0, 10, "a")?.contains(&1))
}

/// Whether a later page refused beside a held page opens once that page answers again, at the
/// cursor it held, with the row wanted as its last.
fn moved(dir: &Path) -> Result<bool, String> {
    let mut list = List::open(dir, "later-moved", vec![first(0), later(1, 10)])?;
    list.land(0, 9, "a")?;
    let refused = list.refused(1);
    Ok(refused == 1 && list.land(0, 10, "a")?.contains(&1))
}

/// Whether a landed later page is asked again, or refused, once the page it continues answers again
/// at the row before the one it was opened after.
fn strayed(dir: &Path) -> Result<bool, String> {
    let mut list = List::open(dir, "later-strayed", vec![first(0), later(1, 10)])?;
    if !list.land(0, 10, "a")?.contains(&1) {
        return Err("the later page did not open".to_owned());
    }
    list.land(1, 20, "b")?;
    Ok(list.land(0, 9, "c")?.contains(&1) || list.refused(1) > 0)
}

/// The pages refused in their own turn: list 1's as one turn's answers leave it none to wait for
/// and open list 0's page alone, and list 2's scoped while that page is on the wire.
fn beside(dir: &Path) -> Result<[bool; 2], String> {
    let hold = vec![
        first(0),
        sealed(1, "x"),
        of(1, &first(2)),
        of(1, &later(3, 30)),
    ];
    let mut list = List::open(dir, "later-beside", hold)?;
    if !list.land_all(&[(0, 10, "a"), (2, 20, "b")])?.contains(&1) {
        return Err("the page of the deployment's own cursor did not open".to_owned());
    }
    let same = list.refused(3) == 1;
    list.scope(vec![of(2, &later(4, 40))], Vec::new())?;
    Ok([same, list.refused(4) == 1])
}

pub(super) fn later_pages(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let sizes = (n as u64, 10 * n as u64);
    let [small, large] = [waited(dir, n)?, waited(dir, 10 * n)?];
    let mut held = line(
        "later: pages waiting on a list's first pages, refused before the last lands",
        "refusals",
        sizes,
        (small.0, large.0),
        "0",
        small.0 + large.0 == 0,
    );
    held &= line(
        "later: pages waiting on a list's first pages, refused once after the last lands",
        "pages refused",
        sizes,
        (small.1, large.1),
        "every page",
        (small.1, large.1) == sizes,
    );
    held &= line(
        "later: pages waiting on a list's first pages",
        "looks at the list, a page",
        sizes,
        (small.2, large.2),
        "<= 2x",
        large.2 <= 2 * small.2.max(1),
    );
    let refusals = closed(dir, n)?;
    held &= line(
        "later: a list closed whole while its pages wait",
        "refusals",
        (sizes.0, sizes.0),
        (refusals, refusals),
        "0",
        refusals == 0,
    );
    let [same, scoped] = beside(dir)?;
    for (name, refused) in [
        ("as another list's page opens alone", same),
        ("as it is scoped, another list's page on the wire", scoped),
    ] {
        let refused_count = u64::from(refused);
        held &= line(
            &format!("later: a page its list owes no answer, refused in the same turn {name}"),
            "refused",
            (1, 1),
            (refused_count, refused_count),
            "1",
            refused,
        );
    }
    for (name, opens) in [
        ("each page opened as the one before it lands", chained(dir)?),
        (
            "a refused page opened by a first page landing at its row",
            reopened(dir)?,
        ),
        (
            "a refused page opened by a held page's last row moving to its row",
            moved(dir)?,
        ),
        (
            "a landed page asked again or refused as the page it continues ends earlier",
            strayed(dir)?,
        ),
    ] {
        let opens_count = u64::from(opens);
        held &= line(
            &format!("later: {name}"),
            "opened",
            (1, 1),
            (opens_count, opens_count),
            "1",
            opens,
        );
    }
    Ok(held)
}
