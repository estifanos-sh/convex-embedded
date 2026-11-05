//! The in-process device and deployment the store gates and the memory rows share: real stores,
//! one a device, driven through the field store's receivers against a deployment on the same
//! engine. With `RICH=1` the field is a text with marks, and every handler is the kinds
//! harness's rich application (`merge::apps::mutate`).

pub(crate) mod device;
pub(crate) mod inputs;

use std::path::Path;

/// The id a device mints for the `at`th row of `table`.
pub(crate) fn minted(table: &str, at: usize) -> String {
    value::Minted {
        table,
        bits: u128::try_from(at).unwrap_or_default().to_be_bytes(),
    }
    .text()
}

pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

pub(crate) fn fresh(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    if path.exists() {
        if let Err(error) = std::fs::remove_dir_all(&path) {
            eprintln!("{}: {error}", path.display());
        }
    }
    if let Err(error) = std::fs::create_dir_all(&path) {
        eprintln!("{}: {error}", path.display());
    }
    path.join("store").to_string_lossy().into_owned()
}
