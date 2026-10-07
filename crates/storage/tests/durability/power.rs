//! Law (Fence, Atomicity, Order): a power cut keeps each file's synced bytes plus any subset of
//! its later writes. For any drawn history of document commits (inserts, updates and deletes),
//! WAL fences, leader fence writes, checkpoints, bounded checkpoint steps and reopens, a cut after
//! any file operation reopens to a store whose rows are the rows after some prefix of its commits,
//! each whole, no shorter than what a returned fence, checkpoint or close covered; whose index
//! agrees with its rows; whose leader fence is past every leader fence write such a durable point
//! covered (a leader fence write is not one itself: only in-browser peers read it, and a power
//! cut ends them all); and which accepts and fences later work.

#![cfg(feature = "testkit")]

use std::sync::Arc;

use crate::support;
use hegel::generators as gs;
use hegel::{Generator, TestCase};
use lsm::{Cut, MemoryIo};
use storage::{EmbeddedStore, Order, ReadSpec};
use support::rows::{commit, ordered, read, spec, Model};
use support::{parse_docs, vals_schema};

fn open(io: &Arc<MemoryIo>, path: &str) -> EmbeddedStore {
    let store = storage::testkit::open_on(Arc::clone(io) as _, path).expect("open");
    store.setup(&vals_schema()).expect("setup");
    store
}

/// After each step: the operations journaled, the commits made and fenced, the leader fence the
/// last durable point covered, and the last leader fence written.
struct Mark {
    operations: usize,
    made: usize,
    fenced: usize,
    leader: i64,
    written: i64,
}

/// The rows a store holds, by id, with the write that set each.
fn rows(store: &EmbeddedStore) -> Vec<(String, Option<f64>)> {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "vals".into(),
            page_size: Some(10_000),
            ..ReadSpec::default()
        })
        .expect("rows");
    let mut rows: Vec<_> = parse_docs(&page)
        .iter()
        .map(|doc| {
            (
                doc["_id"].as_str().expect("id").to_owned(),
                doc["write"].as_f64(),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

fn expected(model: &Model) -> Vec<(String, Option<f64>)> {
    model
        .iter()
        .map(|(id, row)| (id.clone(), Some(f64::from(row.write))))
        .collect()
}

/// A drawn history run to its end: its journal, every state it committed, and its marks.
struct Run {
    io: Arc<MemoryIo>,
    path: String,
    states: Vec<Model>,
    marks: Vec<Mark>,
    next: u32,
}

impl Run {
    fn draw(tc: &TestCase) -> Self {
        let path = storage::testkit::Scratch::path("power.db");
        let path = path.to_str().expect("path").to_owned();
        let io = Arc::new(MemoryIo::new());
        let mut store = open(&io, &path);
        let mut model = Model::new();
        let mut states = vec![model.clone()];
        let mut next = 0;
        let mut marks = vec![Mark {
            operations: io.operations(),
            made: 0,
            fenced: 0,
            leader: 0,
            written: 0,
        }];
        for _ in 0..tc.draw(gs::integers::<usize>().min_value(3).max_value(16)) {
            let last = marks.last().expect("a mark");
            let (mut fenced, mut leader, mut written) = (last.fenced, last.leader, last.written);
            match tc.draw(gs::integers::<u8>().max_value(9)) {
                0..=4 => {
                    commit(tc, &store, &mut model, &mut next);
                    states.push(model.clone());
                }
                5 => {
                    store.wal().fence_write().expect("fence");
                    fenced = states.len() - 1;
                    leader = written;
                }
                6 => {
                    written = store
                        .fence()
                        .write()
                        .expect("leader fence")
                        .parse()
                        .expect("fence");
                }
                7 => {
                    store.maintenance().drain().expect("drain");
                    fenced = states.len() - 1;
                    leader = written;
                }
                8 => {
                    let frames = tc.draw(gs::integers::<u64>().min_value(1).max_value(64));
                    store.maintenance().step(frames).expect("step");
                }
                _ => {
                    store.close().expect("close");
                    drop(store);
                    fenced = states.len() - 1;
                    leader = written;
                    store = open(&io, &path);
                }
            }
            marks.push(Mark {
                operations: io.operations(),
                made: states.len() - 1,
                fenced,
                leader,
                written,
            });
        }
        Self {
            io,
            path,
            states,
            marks,
            next,
        }
    }

    /// Reopens the image of a drawn cut after `at` operations and holds it to the law.
    fn check(&mut self, tc: &TestCase, at: usize) {
        let before = self.marks.iter().filter(|mark| mark.operations <= at);
        let fenced = before.clone().map(|mark| mark.fenced).max().unwrap_or(0);
        let leader = before.map(|mark| mark.leader).max().unwrap_or(0);
        let made = self
            .marks
            .iter()
            .find(|mark| mark.operations >= at)
            .map_or(self.states.len() - 1, |mark| mark.made);
        let most = self.io.pending(at).values().copied().max().unwrap_or(0);
        let cut = tc.draw(gs::sampled_from(Cut::families(most)).print_as_debug());
        let image = Arc::new(self.io.image(at, |_, _| cut));
        let reopened = open(&image, &self.path);
        let found = rows(&reopened);
        let prefix = self.states[..=made]
            .iter()
            .rposition(|state| expected(state) == found)
            .unwrap_or_else(|| panic!("after {at} operations the rows are no commit prefix"));
        assert!(
            prefix >= fenced,
            "after {at} operations the store holds {prefix} commits, {fenced} were fenced"
        );
        let state = &self.states[prefix];
        assert_eq!(
            read(&reopened, &spec(None, Order::Asc), state.len()),
            ordered(state),
            "after {at} operations the index disagrees with the rows"
        );
        let written: i64 = reopened
            .fence()
            .write()
            .expect("a later fence write")
            .parse()
            .expect("fence");
        assert!(
            written > leader,
            "after {at} operations the leader fence went back to {written} from {leader}"
        );
        let mut later = state.clone();
        commit(tc, &reopened, &mut later, &mut self.next);
        reopened.wal().fence_write().expect("a later fence");
    }
}

#[test]
fn every_cut_of_a_drawn_history_reopens_to_a_fenced_prefix_whose_index_agrees() {
    hegel::Hegel::new(|tc: TestCase| {
        let mut run = Run::draw(&tc);
        let total = run.io.operations();
        let mut cuts: Vec<usize> = tc.draw(
            gs::vecs(gs::integers::<usize>().max_value(total))
                .min_size(1)
                .max_size(12),
        );
        cuts.push(total);
        for at in cuts {
            run.check(&tc, at);
        }
    })
    .settings(support::settings(200))
    .run();
}
