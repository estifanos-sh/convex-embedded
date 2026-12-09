//! `named <records> [rows.json]`: a field's log spelled as the deployment logs it
//! (docs/spec/fields/merge.yaml, Named; docs/spec/fields/log.yaml, Spelled) against the same rows
//! spelled whole, on `resident`'s rich histories (78% keystrokes, 12% marks, 10% deletes), at 2
//! and 8 writers, at `records` and ten times it, stamps a deployment's microseconds. Each history
//! prints one JSON line: the blocks and bytes reading each allocates a row on the counting
//! allocator, and whether every named row reads back as its closed row and folds to one view, read in log order
//! and in a causal arrival order of its own, and whether each row's sealed bound, its frontier
//! but its own writer, is the one its author spelled. A refusal line then logs a writer's row
//! after its previous row was refused unlogged, spelled against that previous row (red: its
//! frontier names less than its author saw) and against its last logged row (green). With
//! `rows.json`, the rows of the 8 writers' marks history at `records` are written beside their bases and named bytes for
//! `bench/walker.ts named`, which spells them in the TypeScript port.
use std::collections::VecDeque;

use sequence::fold::{Base, Bases, Fold, Frontier, Pager, Row};
use sequence::{Kind, Writer};
use serde_json::json;

use super::fold::hex;
use super::resident::{Shape, fail, history, per, viewed};

type Fail = Box<dyn std::error::Error>;

/// A deployment's stamp, `floor(snapshot / 1000)`, a push about 138 ms after the one before.
const STAMP_BASE: u64 = 1_763_600_000_000_000;
const STAMP_STEP: u64 = 137_911;

/// The sealed bound's frontier: each writer but `writer`, with its counter.
fn bound(frontier: &Frontier, writer: &Writer) -> Vec<(Writer, u64)> {
    frontier
        .entries()
        .iter()
        .filter(|(named, _)| named != writer)
        .copied()
        .collect()
}

/// Reads `named` in `order` against bases of its own, as a device reads its feed.
fn read(named: &[Vec<u8>], order: &[usize]) -> Result<Vec<Row>, Fail> {
    let mut bases = Bases::default();
    let mut rows = vec![None; named.len()];
    for at in order {
        let row = bases
            .read(&named[*at])
            .map_err(fail)?
            .ok_or("a named row whose base its reader lacks")?;
        bases.advance(&row);
        rows[*at] = Some(row);
    }
    Ok(rows.into_iter().flatten().collect())
}

/// Each writer's base as a device keeps it, one encoded record a writer (docs/spec/fields/merge.yaml,
/// Named), read and written as `fields_tail` reads and writes them.
#[derive(Default)]
struct Kept(Vec<(Writer, Vec<u8>)>);

impl Kept {
    /// A page's reading, with the base of each writer its rows name loaded.
    fn page(&self, rows: &[Vec<u8>]) -> Result<(Pager, usize), Fail> {
        let mut reading = Pager::default();
        let mut loaded = 0;
        for bytes in rows {
            let writer = Pager::writer(bytes).map_err(fail)?;
            if !reading.holds(&writer) {
                let base = match self.0.binary_search_by(|(held, _)| held.cmp(&writer)) {
                    Ok(at) => {
                        loaded += self.0[at].1.len();
                        Some(Base::decode(&self.0[at].1).map_err(fail)?)
                    }
                    Err(_) => None,
                };
                reading.load(writer, base);
            }
        }
        Ok((reading, loaded))
    }

    fn keep(&mut self, moved: &Bases) {
        for (writer, base) in moved.entries() {
            let bytes = base.encode();
            match self.0.binary_search_by(|(held, _)| held.cmp(writer)) {
                Ok(at) => self.0[at].1 = bytes,
                Err(at) => self.0.insert(at, (*writer, bytes)),
            }
        }
    }

    fn bytes(&self) -> usize {
        self.0.iter().map(|(_, bytes)| bytes.len()).sum()
    }
}

/// `named` read as a device reads its feed's pages: seven rows a page, the first five at or below
/// its cursor, each page read whole and dropped first, which must leave its bases as they were.
fn pages(named: &[Vec<u8>], closed: &[Row]) -> Result<bool, Fail> {
    let mut kept = Kept::default();
    let mut from = 0;
    while from < named.len() {
        let page = &named[from..named.len().min(from + 7)];
        let (mut dropped, _) = kept.page(page)?;
        for bytes in page {
            dropped.read(bytes).map_err(fail)?;
        }
        drop(dropped);
        let (mut reading, _) = kept.page(page)?;
        for (at, bytes) in page.iter().enumerate() {
            let row = reading
                .read(bytes)
                .map_err(fail)?
                .ok_or("a page's row whose base its reader lacks")?;
            if *row != closed[from + at] {
                return Ok(false);
            }
        }
        let prefix = page.len().min(5);
        kept.keep(&reading.through(prefix));
        from += prefix;
    }
    Ok(true)
}

/// `named` read a page a row, as a device keeps up with a field's typists: what loading,
/// reading and keeping its bases allocates, and the bytes the bases take.
fn paged(named: &[Vec<u8>]) -> Result<(heap::Usage, usize, usize, usize), Fail> {
    let mut kept = Kept::default();
    let mut loaded = 0;
    let (usage, read) = crate::HEAP.measure(|| -> Result<usize, Fail> {
        let mut read = 0;
        for bytes in named {
            let (mut page, bases) = kept.page(std::slice::from_ref(bytes))?;
            loaded += bases;
            if page.read(bytes).map_err(fail)?.is_some() {
                read += 1;
            }
            kept.keep(&page.through(1));
        }
        Ok(read)
    });
    Ok((usage, read?, kept.bytes(), loaded))
}

/// `rows` folded in `order`.
fn folded(rows: &[Row], order: &[usize]) -> Result<Fold, Fail> {
    let mut fold = Fold::new(Kind::Rich, Fold::TOP);
    for at in order {
        fold.apply(&rows[*at]).map_err(fail)?;
    }
    Ok(fold)
}

/// A causal order other than the log's: each step takes the next row of the first writer, in a
/// rotation that moves every step, whose row names nothing not yet taken.
fn arrival(closed: &[Row]) -> Result<Vec<usize>, Fail> {
    let mut writers: Vec<Writer> = Vec::new();
    let mut queues: Vec<VecDeque<usize>> = Vec::new();
    for (at, row) in closed.iter().enumerate() {
        let slot = if let Some(slot) = writers.iter().position(|writer| *writer == row.writer) {
            slot
        } else {
            writers.push(row.writer);
            queues.push(VecDeque::new());
            writers.len() - 1
        };
        queues[slot].push_back(at);
    }
    let mut taken = Frontier::default();
    let mut order = Vec::with_capacity(closed.len());
    let mut turn = writers.len().saturating_sub(1);
    while order.len() < closed.len() {
        let ready = (0..writers.len())
            .map(|step| (turn + step) % writers.len())
            .find(|slot| {
                queues[*slot].front().is_some_and(|at| {
                    let row = &closed[*at];
                    row.frontier.entries().iter().all(|(writer, counter)| {
                        *writer == row.writer || taken.get(writer) >= *counter
                    })
                })
            })
            .ok_or("no row of the log is ready")?;
        let at = queues[ready].pop_front().ok_or("an empty queue")?;
        taken.raise(closed[at].writer, closed[at].counter);
        order.push(at);
        turn = (turn + writers.len() - 1) % writers.len();
    }
    Ok(order)
}

#[expect(
    clippy::too_many_lines,
    reason = "one history's measures, in the order printed"
)]
fn case(records: u64, writers: usize, marks: bool, out: Option<&str>) -> Result<bool, Fail> {
    let shape = if marks {
        Shape::Marks
    } else {
        Shape::Keystrokes
    };
    let (log, _) = history(records, writers, shape)?;
    let mut bases = Bases::default();
    let (mut closed, mut named, mut whole) = (Vec::new(), Vec::new(), Vec::new());
    let mut spelled = Vec::new();
    let mut sealed = 0usize;
    for authored in &log {
        let row = Row {
            stamp: STAMP_BASE + authored.stamp * STAMP_STEP,
            ..authored.clone()
        };
        let base = bases.get(&row.writer).cloned();
        let bytes = bases.log(&row);
        let held = bases
            .get(&row.writer)
            .ok_or("a logged row its bases lack")?;
        let row = Row {
            frontier: held.frontier.clone(),
            ..row
        };
        if bound(&authored.frontier, &row.writer) != bound(&row.frontier, &row.writer) {
            sealed += 1;
        }
        let encoded = row.encode();
        if out.is_some() {
            spelled.push(json!({
                "row": hex(&encoded),
                "base": base.map(|base| hex(&Row {
                    writer: row.writer,
                    counter: base.counter,
                    stamp: base.stamp,
                    frontier: base.frontier,
                    ops: Vec::new(),
                }.encode())),
                "named": hex(&bytes),
            }));
        }
        whole.push(encoded);
        named.push(bytes);
        closed.push(row);
    }
    let order: Vec<usize> = (0..closed.len()).collect();
    let mut reading = Bases::default();
    let mut read_back = Vec::with_capacity(named.len());
    let (named_usage, named_read) = crate::HEAP.measure(|| -> Result<(), Fail> {
        for bytes in &named {
            let row = reading
                .read(bytes)
                .map_err(fail)?
                .ok_or("a named row whose base its reader lacks")?;
            reading.advance(&row);
            read_back.push(row);
        }
        Ok(())
    });
    named_read?;
    let (paged_usage, paged, _, _) = paged(&named)?;
    let paged = paged == named.len() && pages(&named, &closed)?;
    let mut fold = folded(&read_back, &order)?;
    let mut decoded = Vec::with_capacity(whole.len());
    let (whole_usage, whole_read) = crate::HEAP.measure(|| -> Result<(), Fail> {
        for bytes in &whole {
            decoded.push(Row::decode(bytes).map_err(fail)?);
        }
        Ok(())
    });
    whole_read?;
    let mut plain = Fold::new(Kind::Rich, Fold::TOP);
    for row in &decoded {
        plain.apply(row).map_err(fail)?;
    }
    let view = viewed(&mut plain)?;
    let back = read_back == closed && decoded == closed && paged;
    let logged = viewed(&mut fold)? == view;
    let arrived = arrival(&closed)?;
    let moved = arrived
        .iter()
        .enumerate()
        .filter(|(at, row)| at != *row)
        .count();
    let arrived_rows = read(&named, &arrived)?;
    let mut arrived_fold = folded(&arrived_rows, &arrived)?;
    let arrived_one = viewed(&mut arrived_fold)? == view && arrived_rows == closed;
    let rows = closed.len();
    println!(
        "{}",
        json!({
            "case": if marks { "marks" } else { "typing" },
            "writers": writers,
            "rows": rows,
            "named read": {
                "blocks a row": per(named_usage.blocks, rows),
                "allocated a row": per(named_usage.allocated, rows),
            },
            "named read, a page a row": {
                "blocks a row": per(paged_usage.blocks, rows),
                "allocated a row": per(paged_usage.allocated, rows),
            },
            "whole read": {
                "blocks a row": per(whole_usage.blocks, rows),
                "allocated a row": per(whole_usage.allocated, rows),
            },
            "reads back": back,
            "one view in log order": logged,
            "one view in arrival order": arrived_one,
            "rows the arrival order moves": moved,
            "sealed bounds the author spelled otherwise": sealed,
        })
    );
    if let Some(path) = out {
        std::fs::write(path, serde_json::to_vec(&spelled)?)?;
    }
    Ok(back && logged && arrived_one && sealed == 0)
}

/// docs/spec/fields/merge.yaml, Named: `a`'s third row after its second was refused unlogged.
fn refusal() -> Result<bool, Fail> {
    let (a, b) = (Writer::replica("named a"), Writer::replica("named b"));
    let row = |writer, counter, frontier: Vec<(Writer, u64)>| Row {
        writer,
        counter,
        stamp: STAMP_BASE + counter,
        frontier: Frontier::new(frontier),
        ops: Vec::new(),
    };
    let first = row(a, 1, Vec::new());
    let seen = row(b, 3, vec![(b, 2)]);
    let refused = row(a, 2, vec![(a, 1), (b, 3)]);
    let third = row(a, 3, vec![(a, 2), (b, 3)]);
    let mut logged = Bases::default();
    for held in [
        &first,
        &row(b, 1, Vec::new()),
        &row(b, 2, vec![(b, 1)]),
        &seen,
    ] {
        drop(logged.log(held));
    }
    let mut previous = logged.clone();
    previous.advance(&refused);
    let red = previous.spell(&third);
    let expanded = logged.get(&a).map_or_default(|base| base.frontier.get(&b));
    let reader = logged.clone();
    let green = logged.log(&third);
    let named = |bytes: &[u8]| -> Result<Option<u64>, Fail> {
        Ok(reader
            .read(bytes)
            .map_err(fail)?
            .map(|row| row.frontier.get(&b)))
    };
    let (red, green) = (named(&red)?, named(&green)?);
    let kept = green == Some(3);
    println!(
        "{}",
        json!({
            "case": "refused unlogged",
            "authored names b at": 3,
            "previous row rule": red.map_or_else(|| json!("unread: its base was never logged"), |named| json!(named)),
            "previous row rule expanded over a's last logged row names b at": expanded,
            "last logged row rule": green,
            "names all its author saw": kept,
        })
    );
    Ok(kept && red != Some(3) && expanded < 3)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let records: u64 = args
        .first()
        .and_then(|records| records.parse().ok())
        .ok_or("usage: bench-merge merge named <records> [rows.json]")?;
    let out = args.get(1).map(String::as_str);
    let mut held = true;
    for marks in [true, false] {
        for writers in [2, 8] {
            for scale in [records, records * 10] {
                let written = out.filter(|_| marks && writers == 8 && scale == records);
                held &= case(scale, writers, marks, written).map_err(|error| error.to_string())?;
            }
        }
    }
    held &= refusal().map_err(|error| error.to_string())?;
    if held {
        Ok(())
    } else {
        Err("a named row reads otherwise than its closed row".to_owned())
    }
}
