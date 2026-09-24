//! A test's store paths live in a scratch directory it owns, gone when the test ends.

use storage::testkit::Scratch;

#[test]
fn a_tests_scratch_is_gone_when_its_thread_ends() {
    let (path, dir) = std::thread::spawn(|| {
        let path = Scratch::path("store.db");
        std::fs::write(&path, "held").unwrap();
        let dir = path.parent().unwrap().to_owned();
        (path, dir)
    })
    .join()
    .unwrap();
    assert!(!path.exists());
    assert!(!dir.exists());
}

#[test]
fn an_owned_scratch_is_gone_when_it_drops_and_never_repeats_a_path() {
    let scratch = Scratch::new();
    let dir = scratch.dir().to_owned();
    let (first, second) = (scratch.join("store.db"), scratch.join("store.db"));
    assert_ne!(first, second);
    std::fs::write(&first, "held").unwrap();
    assert_ne!(Scratch::new().dir(), dir.as_path());
    drop(scratch);
    assert!(!dir.exists());
}
