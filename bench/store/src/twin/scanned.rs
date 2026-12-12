//! `bench-store twin scanned`: the engine's scans against a plain ordered map, seed by seed. Each
//! round commits a few writes, deletes and range deletions, scanning inside the transaction what
//! it staged; then scans and reads at the newest stamp, scans each held snapshot whole, and now
//! and then runs maintenance to its end. One transaction in six aborts after its staged scans, and
//! some delete a run of keys one by one, each followed by a seek for the first key left from it. Every scan takes a drawn bound of each kind on each side,
//! either order and a small limit, so a seek past a deleted range or a buried run of deletes
//! (docs/spec/storage/lsm.yaml, Merged, Fragments, Buried) lands mid-walk in both directions.

use std::collections::BTreeMap;
use std::ops::Bound::{self, Excluded, Included, Unbounded};
use std::sync::Arc;

use lsm::{Engine, Error, Io, MemoryIo, Next, Options, Order, Transaction, Wake};

const SEEDS: u64 = 100;
const ROUNDS: u64 = 3_000;
const KEYS: u64 = 64;

type Rows = Vec<(Vec<u8>, Vec<u8>)>;
type Model = BTreeMap<Vec<u8>, Vec<u8>>;

struct Draw(u64);

impl Draw {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below
    }

    fn key(&mut self, below: u64) -> Vec<u8> {
        format!("k{:03}", self.next(below)).into_bytes()
    }

    fn bound(&mut self) -> Bound<Vec<u8>> {
        match self.next(3) {
            0 => Unbounded,
            1 => Included(self.key(KEYS + 6)),
            _ => Excluded(self.key(KEYS + 6)),
        }
    }

    fn order(&mut self) -> Order {
        if self.next(2) == 0 {
            Order::Asc
        } else {
            Order::Desc
        }
    }

    fn limit(&mut self) -> usize {
        usize::try_from(1 + self.next(5)).unwrap_or(1)
    }
}

fn crossed(lower: &Bound<Vec<u8>>, upper: &Bound<Vec<u8>>) -> bool {
    match (lower, upper) {
        (Included(low), Included(high)) => low > high,
        (Included(low) | Excluded(low), Included(high) | Excluded(high)) => low >= high,
        _ => false,
    }
}

fn expected(
    model: &Model,
    bounds: (&Bound<Vec<u8>>, &Bound<Vec<u8>>),
    order: Order,
    limit: usize,
) -> Rows {
    let range = model.range::<Vec<u8>, _>((bounds.0.as_ref(), bounds.1.as_ref()));
    let pair = |(key, value): (&Vec<u8>, &Vec<u8>)| (key.clone(), value.clone());
    match order {
        Order::Asc => range.take(limit).map(pair).collect(),
        Order::Desc => range.rev().take(limit).map(pair).collect(),
    }
}

/// One scan against the model: none when they agree or the bounds cross, else what differed.
fn scan(txn: &Transaction, model: &Model, draw: &mut Draw) -> Result<Option<String>, Error> {
    let (lower, upper) = (draw.bound(), draw.bound());
    let (order, limit) = (draw.order(), draw.limit());
    if crossed(&lower, &upper) {
        return Ok(None);
    }
    let got = txn.scan(
        lower.as_ref().map(Vec::as_slice),
        upper.as_ref().map(Vec::as_slice),
        order,
        limit,
    )?;
    let want = expected(model, (&lower, &upper), order, limit);
    let keys = |rows: &Rows| {
        rows.iter()
            .map(|(key, _)| String::from_utf8_lossy(key).into_owned())
            .collect::<Vec<_>>()
    };
    Ok((got != want).then(|| {
        format!(
            "{lower:?} {upper:?} {order:?} limit {limit}: got {:?}, the model {:?}",
            keys(&got),
            keys(&want)
        )
    }))
}

/// One seed's rounds: the checks it made, or the first that failed.
fn seeded(seed: u64) -> Result<Result<u64, String>, Error> {
    let io: Arc<dyn Io> = Arc::new(MemoryIo::new());
    let engine = Arc::new(Engine::spooled(io, "scanned", Options::default())?);
    let mut draw = Draw(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut model = Model::new();
    let mut snapshots: Vec<(Transaction, Model)> = Vec::new();
    let mut checks = 0;
    for round in 0..ROUNDS {
        let failed =
            |what: &str, line: String| Err(format!("seed {seed} round {round} {what}: {line}"));
        let mut txn = engine.transaction();
        let mut staged = model.clone();
        for _ in 0..=draw.next(6) {
            match draw.next(10) {
                0..=3 => {
                    let key = draw.key(KEYS);
                    txn.write(&key, round.to_le_bytes());
                    staged.insert(key, round.to_le_bytes().to_vec());
                }
                4..=7 => {
                    let key = draw.key(KEYS);
                    txn.delete(&key);
                    staged.remove(&key);
                }
                8 => {
                    let lower = draw.next(KEYS);
                    for at in lower..(lower + 1 + draw.next(12)).min(KEYS) {
                        let key = format!("k{at:03}").into_bytes();
                        txn.delete(&key);
                        staged.remove(&key);
                        let first = txn.scan(Included(key.as_slice()), Unbounded, Order::Asc, 1)?;
                        let want = expected(&staged, (&Included(key), &Unbounded), Order::Asc, 1);
                        checks += 1;
                        if first != want {
                            return Ok(failed("staged seek after a delete", format!("k{at:03}")));
                        }
                    }
                }
                _ => {
                    let (a, b) = (draw.key(KEYS), draw.key(KEYS));
                    let (lower, upper) = if a <= b { (a, b) } else { (b, a) };
                    txn.delete_range(&lower, &upper);
                    staged.retain(|key, _| *key < lower || *key >= upper);
                }
            }
            if draw.next(4) == 0 {
                checks += 1;
                if let Some(line) = scan(&txn, &staged, &mut draw)? {
                    return Ok(failed("staged scan", line));
                }
            }
        }
        if draw.next(6) == 0 {
            drop(txn);
        } else {
            txn.commit(false)?;
            model = staged;
        }
        for _ in 0..=draw.next(3) {
            let reader = engine.transaction();
            checks += 1;
            if let Some(line) = scan(&reader, &model, &mut draw)? {
                return Ok(failed("scan", line));
            }
            let key = draw.key(KEYS);
            checks += 1;
            if reader.read(&key)? != model.get(&key).cloned() {
                return Ok(failed("read", String::from_utf8_lossy(&key).into_owned()));
            }
        }
        if draw.next(8) == 0 {
            snapshots.push((engine.snapshot()?, model.clone()));
            if snapshots.len() > 3 {
                snapshots.remove(0);
            }
        }
        for (snapshot, at) in &snapshots {
            checks += 1;
            if snapshot.scan(Unbounded, Unbounded, Order::Asc, usize::MAX)?
                != expected(at, (&Unbounded, &Unbounded), Order::Asc, usize::MAX)
            {
                return Ok(failed("snapshot", String::new()));
            }
        }
        if draw.next(5) == 0 {
            let wake = if draw.next(2) == 0 {
                Wake::Commit
            } else {
                Wake::Idle
            };
            let maintenance = engine.maintenance();
            while let Next::Step { budget } = maintenance.wake(wake)? {
                maintenance.step(budget)?;
            }
        }
    }
    Ok(Ok(checks))
}

/// Every seed's rounds; answers whether each agreed with the model throughout.
pub(super) fn scanned() -> bool {
    let mut checks = 0;
    for seed in 1..=SEEDS {
        match seeded(seed) {
            Ok(Ok(made)) => checks += made,
            Ok(Err(line)) => {
                println!("scanned: RED {line}; replay: twin scanned");
                return false;
            }
            Err(error) => {
                println!("scanned: RED seed {seed}: {error}; replay: twin scanned");
                return false;
            }
        }
    }
    println!(
        "scanned: {SEEDS} seeds of {ROUNDS} rounds, {checks} scans, reads and snapshots held to an ordered map"
    );
    true
}
