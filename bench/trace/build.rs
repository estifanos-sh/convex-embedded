//! The listed reds, one row a file (`packages/embedded/bench/oracle/reds.ts`), joined into the one
//! array the harnesses embed, by side then file name, so a cached build is keyed on the rows it
//! holds.

use std::path::{Path, PathBuf};

fn main() -> Result<(), String> {
    let root = directory("CARGO_MANIFEST_DIR")?.join("../../packages/embedded/bench/oracle/reds");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut rows = Vec::new();
    for side in listed(&root)?.iter().filter(|path| path.is_dir()) {
        for row in listed(side)? {
            if row.extension().is_some_and(|extension| extension == "json") {
                rows.push(std::fs::read_to_string(&row).map_err(|error| failed(&row, &error))?);
            }
        }
    }
    let joined = directory("OUT_DIR")?.join("listed.json");
    std::fs::write(&joined, format!("[{}]", rows.join(",")))
        .map_err(|error| failed(&joined, &error))
}

fn directory(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| format!("cargo sets no {name}"))
}

/// `dir`'s entries by name, in whatever order the file system lists them.
fn listed(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = std::fs::read_dir(dir)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|error| failed(dir, &error))?;
    paths.sort();
    Ok(paths)
}

fn failed(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}
