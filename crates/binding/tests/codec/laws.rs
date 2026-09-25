//! Every declared type and call round-trips through its one encoding, and the decoder admits only
//! canonical bytes: whatever it reads encodes back to exactly what it read.

use binding::{draw, echo, TYPES};
use std::sync::atomic::{AtomicUsize, Ordering};

use hegel::{generators as gs, Hegel, TestCase};

fn settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(200)
        .derandomize(true)
        .database(None)
}

fn named(tc: &TestCase) -> &'static str {
    TYPES[tc.draw(gs::integers::<usize>().max_value(TYPES.len() - 1))]
}

#[test]
fn every_value_round_trips_through_its_encoding() {
    let cases = AtomicUsize::new(0);
    Hegel::new(|tc: TestCase| {
        cases.fetch_add(1, Ordering::Relaxed);
        let name = named(&tc);
        let (bytes, debug) = draw(&tc, name).expect("a declared type");
        let (again, read) = echo(name, &bytes)
            .expect("its own encoding decodes")
            .expect("a declared type");
        assert_eq!(again, bytes);
        assert_eq!(read, debug);
    })
    .settings(settings())
    .run();
    assert!(
        cases.into_inner() >= 100,
        "the law ran on too few drawn values"
    );
}

#[test]
fn a_decoder_admits_only_canonical_bytes() {
    Hegel::new(|tc: TestCase| {
        let name = named(&tc);
        let (bytes, _) = draw(&tc, name).expect("a declared type");
        let mut changed = bytes.clone();
        let at = tc.draw(gs::integers::<usize>().max_value(bytes.len()));
        match tc.draw(gs::integers::<u8>().max_value(2)) {
            0 if at < bytes.len() => changed[at] = tc.draw(gs::integers::<u8>()),
            1 => changed.insert(at, tc.draw(gs::integers::<u8>())),
            _ => changed.truncate(at),
        }
        if let Ok(Some((again, _))) = echo(name, &changed) {
            assert_eq!(again, changed);
        }
    })
    .settings(settings())
    .run();
}
