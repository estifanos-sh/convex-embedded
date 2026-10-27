#![expect(
    clippy::print_stderr,
    reason = "a command-line tool reports its failures"
)]

//! The pack compiler: `pack <out> <entry> <dir> <icu> <graph> <schema> <store> [<key>]` compiles
//! every `.js` module under `dir`, named by its path relative to `dir` and entered at `entry`, into
//! the installed pack in the directory `out`: the `app` section (the application's modules, as its
//! item `schema` the encoded store schema the file `store` holds, and as its item `functions` what
//! the modules register once evaluated), the `shim` section (every module under `shim/`), each
//! `<digest>.sec`, and the `manifest` naming them and the `icu` section (the data file `icu`) with
//! the module graph and schema hashes `graph` and `schema`. ICU's section is never written to
//! `out`: it is the package's own file, which every host takes from the package, so no
//! application's tree holds a copy (docs/spec/runtime/pack/placing.md, Icu). When the file `key` is
//! named, it holds the 32-byte seed of the developer's Ed25519 signing key, and the manifest is
//! signed with it; a file, never an argument, so the secret is in no process list.
//!
//! A section already placed whose bytes hash to its digest is kept and the manifest is written
//! last, through one rename, so a reader of `out` sees the old pack or the new one whole; every
//! other section file, and any half-written file, is deleted after it. `out` is a build output:
//! anything there that is not a directory is removed before the directory is made.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use pack::{Digest, Manifest, Section};
use runtime::{Compiler, ENGINE};

const MANIFEST: &str = "manifest";

fn sources(dir: &Path, at: &Path, out: &mut Vec<(String, String)>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(at)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(dir, &path, out)?;
        } else if path.extension().is_some_and(|extension| extension == "js") {
            let name = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((name, std::fs::read_to_string(&path)?));
        }
    }
    Ok(())
}

fn failed(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// `bytes` written to `path` through a sibling renamed over it.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let written = path.with_extension("part");
    std::fs::write(&written, bytes)
        .and_then(|()| std::fs::rename(&written, path))
        .map_err(|error| failed(path, &error))
}

/// The section `name`, its file placed in `out` unless it is there already.
fn place(out: &Path, name: &str, bytes: &[u8]) -> Result<Section, String> {
    let size = u64::try_from(bytes.len()).map_err(|_| format!("section {name} is too long"))?;
    let section = Section::new(name, Digest::of(bytes), size)
        .ok_or_else(|| format!("no section can be named {name}"))?;
    let path = out.join(section.file());
    if std::fs::read(&path).map(|held| Digest::of(&held)).ok() != Some(section.digest) {
        replace(&path, bytes)?;
    }
    Ok(section)
}

fn run(args: &[String]) -> Result<(), String> {
    let (named, key) = match args {
        [named @ .., key] if named.len() == 7 => (named, Some(key)),
        named => (named, None),
    };
    let [out, entry, dir, icu, graph, schema, store] = named else {
        return Err(
            "usage: pack <out> <entry> <dir> <icu> <graph> <schema> <store> [<key>]".to_owned(),
        );
    };
    let secret = key
        .map(|key| {
            let bytes = std::fs::read(key).map_err(|error| failed(Path::new(key), &error))?;
            <[u8; 32]>::try_from(bytes.as_slice())
                .map_err(|_| format!("{key} is no 32-byte Ed25519 seed"))
        })
        .transpose()?;
    let digest = |hex: &str| Digest::decode(hex).ok_or_else(|| format!("{hex} is no digest"));
    let (graph, schema) = (digest(graph)?, digest(schema)?);
    let mut held = Vec::new();
    sources(Path::new(dir), Path::new(dir), &mut held)
        .map_err(|error| failed(Path::new(dir), &error))?;
    let store = std::fs::read(store).map_err(|error| failed(Path::new(store), &error))?;
    let data = std::fs::read(icu).map_err(|error| failed(Path::new(icu), &error))?;
    if Digest::of(&data) != icu::DATA {
        return Err(format!("{icu} is not the ICU data the engine pins"));
    }
    let compiled = Compiler::sections(
        entry,
        &held,
        vec![("schema".to_owned(), store)],
        Path::new(icu),
    )
    .map_err(|error| error.to_string())?;
    let out = Path::new(out);
    if std::fs::symlink_metadata(out).is_ok_and(|held| !held.is_dir()) {
        std::fs::remove_file(out).map_err(|error| failed(out, &error))?;
    }
    std::fs::create_dir_all(out).map_err(|error| failed(out, &error))?;
    let size = u64::try_from(data.len()).map_err(|_| "the ICU data is too long".to_owned())?;
    let mut sections =
        vec![Section::new("icu", icu::DATA, size).ok_or_else(|| "no icu section".to_owned())?];
    for (name, bytes) in &compiled {
        sections.push(place(out, name, bytes)?);
    }
    let named: Vec<String> = sections.iter().skip(1).map(Section::file).collect();
    let mut manifest =
        Manifest::new(ENGINE, graph, schema, sections).map_err(|error| error.to_string())?;
    if let Some(secret) = &secret {
        manifest.sign(secret);
    }
    replace(&out.join(MANIFEST), &manifest.encode())?;
    for placed in std::fs::read_dir(out).map_err(|error| failed(out, &error))? {
        let path = placed.map_err(|error| failed(out, &error))?.path();
        let file = path
            .file_name()
            .and_then(|file| file.to_str())
            .unwrap_or_default();
        let extension = path.extension().and_then(|extension| extension.to_str());
        let stale = extension == Some("part")
            || extension == Some("sec") && !named.iter().any(|name| name == file);
        if stale {
            std::fs::remove_file(&path).map_err(|error| failed(&path, &error))?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pack: {error}");
            ExitCode::FAILURE
        }
    }
}
