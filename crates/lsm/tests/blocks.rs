//! Law: segment blocks hold their entries compressed when that pays, and whole otherwise; either
//! way a reopened engine reads back exactly the values written, whatever mix of repeated words,
//! runs and unrepeated bytes they hold.

mod support;

use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::Arc;

use hegel::generators as gs;
use hegel::TestCase;
use lsm::{Batch, Engine, MemoryIo, Order};
use support::settings;

/// A value drawn as pieces: a word from a small drawn vocabulary, a run of one byte, or bytes
/// that repeat nothing, so blocks mix literals and matches of every length.
fn value(tc: &TestCase, words: &[Vec<u8>]) -> Vec<u8> {
    let mut value = Vec::new();
    for _ in 0..tc.draw(gs::integers::<usize>().max_value(24)) {
        match tc.draw(gs::integers::<u8>().max_value(2)) {
            0 => {
                let word = tc.draw(gs::integers::<usize>().max_value(words.len() - 1));
                value.extend_from_slice(&words[word]);
            }
            1 => {
                let byte = tc.draw(gs::integers::<u8>());
                let length = tc.draw(gs::integers::<usize>().max_value(600));
                value.extend(std::iter::repeat_n(byte, length));
            }
            _ => value.extend(tc.draw(gs::vecs(gs::integers::<u8>()).max_size(300))),
        }
    }
    value
}

#[test]
fn every_value_reads_back_from_its_segment_blocks_after_a_reopen() {
    hegel::Hegel::new(|tc: TestCase| {
        let words: Vec<Vec<u8>> = (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(8)))
            .map(|_| tc.draw(gs::vecs(gs::integers::<u8>()).min_size(1).max_size(12)))
            .collect();
        let io = Arc::new(MemoryIo::new());
        let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
        let mut model = BTreeMap::new();
        for commit in 0..tc.draw(gs::integers::<u16>().min_value(1).max_value(6)) {
            let mut batch = Batch::new();
            for row in 0..tc.draw(gs::integers::<u16>().max_value(40)) {
                let key = format!("row{:04}", commit * 40 + row).into_bytes();
                let value = value(&tc, &words);
                model.insert(key.clone(), value.clone());
                batch.write(key, value);
            }
            engine.commit(batch, false).expect("commit");
            engine.maintenance().drain().expect("drain");
        }
        engine.close().expect("close");
        drop(engine);
        let engine = Engine::open(io as _, "store").expect("reopen");
        let held: BTreeMap<Vec<u8>, Vec<u8>> = engine
            .scan(Bound::Unbounded, Bound::Unbounded, Order::Asc, usize::MAX)
            .expect("scan")
            .into_iter()
            .collect();
        assert_eq!(held, model);
        for (key, value) in &model {
            assert_eq!(engine.read(key).expect("read").as_ref(), Some(value));
        }
    })
    .settings(settings(200))
    .run();
}

/// Blocks of text built from a few words are stored in well under half their bytes; blocks of
/// bytes that repeat nothing are stored whole, never expanded by a compression that did not pay.
#[test]
fn a_block_compresses_when_that_pays_and_is_stored_whole_otherwise() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut noise = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()[0]
    };
    let words = ["sync ", "cache ", "layout ", "crash ", "button ", "index "];
    for (name, compressible) in [("text", true), ("noise", false)] {
        let io = Arc::new(MemoryIo::new());
        let engine = Engine::open(Arc::clone(&io) as _, "store").expect("open");
        let mut batch = Batch::new();
        let mut written = 0;
        for row in 0..400u32 {
            let value: Vec<u8> = if compressible {
                (0..60)
                    .flat_map(|_| words[usize::from(noise()) % words.len()].bytes())
                    .collect()
            } else {
                (0..400).map(|_| noise()).collect()
            };
            written += value.len();
            batch.write(format!("row{row:04}").into_bytes(), value);
        }
        engine.commit(batch, false).expect("commit");
        engine.maintenance().drain().expect("drain");
        let stored = engine.stored().expect("stored");
        eprintln!(
            "BLOCKS {name}: {written} value bytes, {} bytes of entries in {} blocks of {} bytes",
            stored.decoded, stored.blocks, stored.block_bytes
        );
        if compressible {
            assert!(
                stored.block_bytes * 2 < written as u64,
                "{written} bytes of text took {} block bytes",
                stored.block_bytes
            );
        } else {
            // Each block whole: its entries after a length, a checksum and a zero size.
            assert_eq!(stored.block_bytes, stored.decoded + 9 * stored.blocks);
        }
    }
}
