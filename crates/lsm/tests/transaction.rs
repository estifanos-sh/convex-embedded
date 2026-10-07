//! A transaction reads its own writes and range deletions over the engine, commits them as one frame, and an
//! abandoned one leaves nothing; drawn operation sequences hold this against a model, for point, batched
//! and scanned reads alike.

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use hegel::generators as gs;
use hegel::{tuples, TestCase};
use lsm::{Engine, MemoryIo, Order, Transaction};

mod support;

#[derive(Clone, Debug)]
enum Step {
    Write(u8, u8),
    Delete(u8),
    DeleteRange(u8, u8),
    Commit,
    Abandon,
    Checkpoint,
}

impl Step {
    fn decode((kind, a, b): (u8, u8, u8)) -> Self {
        match kind % 14 {
            0..=5 => Self::Write(a % 40, b),
            6..=8 => Self::Delete(a % 40),
            9 => Self::DeleteRange(a % 40, b % 40),
            10 | 11 => Self::Commit,
            12 => Self::Abandon,
            _ => Self::Checkpoint,
        }
    }
}

fn key(index: u8) -> Vec<u8> {
    vec![b'k', index]
}

fn rows(model: &BTreeMap<Vec<u8>, Vec<u8>>) -> Vec<(Vec<u8>, Vec<u8>)> {
    model
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Every read path of `transaction` answers `staged`.
fn agree(transaction: &Transaction, staged: &BTreeMap<Vec<u8>, Vec<u8>>) {
    for index in 0..40 {
        assert_eq!(
            transaction.read(&key(index)).expect("read"),
            staged.get(&key(index)).cloned()
        );
    }
    for batch in [
        (0..40).collect::<Vec<u8>>(),
        (0..40).step_by(11).collect(),
        (0..40).rev().collect(),
        vec![3, 3, 30, 2, 39],
    ] {
        let keys: Vec<Vec<u8>> = batch.iter().map(|index| key(*index)).collect();
        let borrowed: Vec<&[u8]> = keys.iter().map(Vec::as_slice).collect();
        let mut read = vec![None; keys.len()];
        transaction
            .read_many(&borrowed, &mut |at, value| read[at] = Some(value.to_vec()))
            .expect("read many");
        let expected: Vec<_> = keys.iter().map(|held| staged.get(held).cloned()).collect();
        assert_eq!(read, expected);
    }
    let all = transaction
        .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
        .expect("scan");
    assert_eq!(all, rows(staged));
    let tail = transaction
        .scan(
            Bound::Included(key(10).as_slice()),
            Bound::Excluded(key(30).as_slice()),
            Order::Desc,
            5,
        )
        .expect("bounded scan");
    let expected: Vec<_> = staged
        .range(key(10)..key(30))
        .rev()
        .take(5)
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    assert_eq!(tail, expected);
}

#[test]
fn a_transaction_reads_its_writes_and_commits_or_abandons_them_whole() {
    hegel::Hegel::new(|tc: TestCase| {
        let steps: Vec<Step> = tc
            .draw(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                ))
                .min_size(16)
                .max_size(120),
            )
            .into_iter()
            .map(Step::decode)
            .collect();
        let io = Arc::new(MemoryIo::new());
        let engine = Arc::new(Engine::open(Arc::clone(&io) as _, "store").expect("open"));
        let mut committed = BTreeMap::new();
        let mut staged = committed.clone();
        let mut transaction = engine.transaction();
        for step in steps {
            match step {
                Step::Write(index, value) => {
                    transaction.write(key(index), vec![value]);
                    staged.insert(key(index), vec![value]);
                }
                Step::Delete(index) => {
                    transaction.delete(key(index));
                    staged.remove(&key(index));
                }
                Step::DeleteRange(lower, upper) => {
                    transaction.delete_range(key(lower), key(upper));
                    staged.retain(|held, _| *held < key(lower) || *held >= key(upper));
                }
                Step::Commit => {
                    transaction.commit(false).expect("commit");
                    committed = staged.clone();
                    transaction = engine.transaction();
                }
                Step::Abandon => {
                    drop(transaction);
                    staged = committed.clone();
                    transaction = engine.transaction();
                }
                Step::Checkpoint => {
                    drop(transaction);
                    staged = committed.clone();
                    engine.maintenance().drain().expect("drain");
                    transaction = engine.transaction();
                }
            }
            agree(&transaction, &staged);
        }
        drop(transaction);
        engine.close().expect("close");
        let reopened = Engine::open(Arc::clone(&io) as _, "store").expect("reopen");
        assert_eq!(
            reopened
                .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
                .expect("scan"),
            rows(&committed)
        );
    })
    .settings(support::settings(1_000))
    .run();
}
