//! A checkpoint costs the data it folds and merges, and a bounded step costs its budget: draining
//! the whole checkpoint grows no faster than the rows, and the largest step spends the same however
//! many rows there are, whatever segment it seals or index it grows.
//!
//! Seeding is deterministic: the rows fold into one segment, then a rewrite of every row lands in
//! the log, so the measured drain folds that log and merges it with the segment at every
//! scale. The cache is small, so it fills at both scales: its index grows to the cache's bound,
//! never to the store's, from the smallest store drawn.
//! The files are on disk: an in-memory file's growth would be the test's allocation, not the
//! engine's.

use hegel::generators as gs;
use hegel::{tuples, Hegel, TestCase};
use lsm::{Batch, Engine, Options};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support::{self, Dir};
use crate::HEAP;

const BUDGET: usize = 4 * 1024;
/// Bytes a step of `BUDGET` may allocate: its entries decoded and re-encoded, a block of each
/// input, and the pages a growing index or filter adds, however large the store.
const STEP: u64 = 48 * BUDGET as u64;

#[derive(Debug, Clone)]
struct Workload {
    sizes: Vec<u16>,
    /// Odd, so the keys a seed writes are a permutation of its range.
    stride: u32,
    batch: usize,
}

impl Workload {
    fn draw(tc: &TestCase) -> Self {
        let (sizes, stride, batch) = tc.draw(tuples!(
            gs::vecs(gs::integers::<u16>().min_value(8).max_value(400))
                .min_size(1)
                .max_size(16),
            gs::integers::<u32>(),
            gs::integers::<usize>().min_value(1).max_value(32)
        ));
        Self {
            sizes,
            stride: stride | 1,
            batch,
        }
    }

    fn rows(&self, engine: &Engine, count: u32, round: u8) {
        let mut batch = Batch::new();
        for index in 0..count {
            let key = index.wrapping_mul(self.stride);
            let size = usize::from(self.sizes[index as usize % self.sizes.len()]);
            let value: Vec<u8> = (0..size)
                .map(|at: usize| {
                    let turn = u32::try_from(at % 32).unwrap_or_default();
                    key.rotate_left(turn).to_le_bytes()[1] ^ at.to_le_bytes()[0] ^ round
                })
                .collect();
            batch.write(format!("t1/{key:010}").into_bytes(), value);
            if (index as usize + 1).is_multiple_of(self.batch) {
                engine
                    .commit(std::mem::take(&mut batch), false)
                    .expect("commit");
            }
        }
        engine.commit(batch, false).expect("commit");
    }

    fn seeded(&self, dir: &Dir, count: u32) -> Engine {
        let options = Options {
            backlog: u64::MAX,
            cache: 256 * 1024,
            ..Options::default()
        };
        let engine = Engine::open_with(dir.io(), "store", options).expect("open");
        self.rows(&engine, count, 0);
        engine.maintenance().drain().expect("seed");
        self.rows(&engine, count, 1);
        engine
    }
}

/// What draining a whole checkpoint allocates and its fold and merge work, and the bytes the largest step
/// of the same checkpoint in steps allocates.
fn spent(workload: &Workload, shape: &Shape) -> Work {
    let count = u32::try_from(shape.get("rows")).expect("rows");
    let dir = Dir::new();
    let engine = workload.seeded(&dir, count);
    let (whole, ()) = HEAP.measure(|| engine.maintenance().drain().expect("drain"));
    drop(engine);
    let dir = Dir::new();
    let engine = workload.seeded(&dir, count);
    let (mut step, mut work) = (0, 0);
    loop {
        let (usage, done) = HEAP.measure(|| engine.maintenance().step(BUDGET).expect("step"));
        step = step.max(usage.allocated);
        work += done.work;
        assert!(
            done.work <= 2 * BUDGET,
            "a step passed its budget: {done:?}"
        );
        if done.remaining == 0 {
            break;
        }
    }
    assert!(
        step <= STEP,
        "a step allocated {step} bytes, past its bound"
    );
    Work::new()
        .with("whole", whole.allocated)
        .with("work", u64::try_from(work).expect("work"))
        .with("step", step)
}

#[test]
fn a_checkpoint_grows_with_its_rows_and_a_step_costs_its_budget_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::linear("rows", 1_500, 2_000)])
        .slack("whole", 65_536)
        .slack("work", 65_536)
        .steady("step")
        .slack("step", 8 * BUDGET as u64);
    Hegel::new(|tc: TestCase| {
        let workload = Workload::draw(&tc);
        scaling.check(&tc, &mut |shape| spent(&workload, shape));
    })
    .settings(support::settings(4))
    .run();
}
