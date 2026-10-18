//! Checks the vendored ICU4C against the release and the pinned data against the index, then
//! compiles ICU4C and the glue for a native target.
//!
//! `icu4c/` is ICU4C 77.1's `common`, `i18n` and `stubdata` sources with `convex-embedded.patch`
//! applied: every file must match its line in `icu4c/SHA256SUMS`, the release's own bytes, once
//! the patch is taken back out of the files it changes, so nothing in the tree drifts from the
//! release unnoticed. The index (`glue/items.inc`, written by `scripts/generate.ts`) names the
//! digest of the `icudtl.dat` it was cut from, which must be the one `Cargo.lock` pins.
//!
//! A WebAssembly target compiles nothing here: the browser loads ICU4C as a module of its own,
//! which `scripts/build.ts` builds from the same sources.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const ICU: &str = "icu4c";

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed={ICU}");
    println!("cargo:rerun-if-changed=glue");
    verify()?;
    data()?;
    if std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|family| family == "wasm") {
        return Ok(());
    }
    compile();
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest
        .iter()
        .fold(String::with_capacity(64), |mut out, byte| {
            write!(out, "{byte:02x}").ok();
            out
        })
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Every vendored file against the release's digests, the patched ones with the patch reversed.
fn verify() -> Result<(), String> {
    let root = Path::new(ICU);
    let sums = String::from_utf8(read(&root.join("SHA256SUMS"))?).map_err(|e| e.to_string())?;
    let patched = hunks(
        &String::from_utf8(read(&root.join("convex-embedded.patch"))?)
            .map_err(|e| e.to_string())?,
    )?;
    let mut expected = BTreeMap::new();
    for line in sums.lines().filter(|line| !line.starts_with('#')) {
        let (digest, path) = line
            .split_once("  ")
            .ok_or_else(|| format!("SHA256SUMS: malformed line {line}"))?;
        expected.insert(path.to_owned(), digest.to_owned());
    }
    let mut found = Vec::new();
    walk(&root.join("source"), &mut found)?;
    for path in &found {
        let name = path
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let digest = expected
            .remove(&name)
            .ok_or_else(|| format!("{name} is vendored but not in SHA256SUMS"))?;
        let bytes = read(path)?;
        let release = match patched.get(&name) {
            Some(hunks) => unpatch(&name, &bytes, hunks)?,
            None => bytes,
        };
        if hex(&release) != digest {
            return Err(format!(
                "{name} differs from ICU4C 77.1 beyond convex-embedded.patch"
            ));
        }
    }
    if let Some(name) = expected.keys().next() {
        return Err(format!("{name} is in SHA256SUMS but not vendored"));
    }
    Ok(())
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            walk(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

/// One hunk of a unified diff: the line it starts at in the patched file, and its lines.
struct Hunk {
    start: usize,
    lines: Vec<String>,
}

/// The patch's hunks by the file they change, named as `SHA256SUMS` names it.
fn hunks(patch: &str) -> Result<BTreeMap<String, Vec<Hunk>>, String> {
    let mut files: BTreeMap<String, Vec<Hunk>> = BTreeMap::new();
    let mut file: Option<String> = None;
    for line in patch.lines() {
        if let Some(name) = line.strip_prefix("+++ b/") {
            file = Some(name.to_owned());
            files.entry(name.to_owned()).or_default();
        } else if line.starts_with("--- ") {
        } else if let Some(header) = line.strip_prefix("@@ ") {
            let start = header
                .split(' ')
                .find_map(|part| part.strip_prefix('+'))
                .and_then(|range| range.split(',').next())
                .and_then(|start| start.parse::<usize>().ok())
                .ok_or_else(|| format!("convex-embedded.patch: malformed hunk {line}"))?;
            let name = file
                .clone()
                .ok_or("convex-embedded.patch: a hunk before its file")?;
            files.entry(name).or_default().push(Hunk {
                start: start.saturating_sub(1),
                lines: Vec::new(),
            });
        } else if let Some(hunk) = file
            .as_ref()
            .and_then(|name| files.get_mut(name))
            .and_then(|hunks| hunks.last_mut())
        {
            hunk.lines.push(line.to_owned());
        }
    }
    Ok(files)
}

/// `bytes` with `hunks` taken back out: each hunk's context and added lines must stand where it
/// says, and are replaced by its context and removed lines.
fn unpatch(name: &str, bytes: &[u8], hunks: &[Hunk]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("{name}: {e}"))?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for hunk in hunks {
        let before = lines
            .get(at..hunk.start)
            .ok_or_else(|| format!("{name}: a hunk past the end"))?;
        for line in before {
            out.push_str(line);
        }
        at = hunk.start;
        for line in &hunk.lines {
            let (mark, body) = line.split_at(line.len().min(1));
            if mark == "-" {
                out.push_str(body);
                out.push('\n');
                continue;
            }
            if lines.get(at).map(|line| line.trim_end_matches('\n')) != Some(body) {
                return Err(format!(
                    "{name}: convex-embedded.patch does not stand at line {at}"
                ));
            }
            if mark != "+" {
                out.push_str(body);
                out.push('\n');
            }
            at += 1;
        }
    }
    for line in lines.get(at..).unwrap_or_default() {
        out.push_str(line);
    }
    Ok(out.into_bytes())
}

/// The pinned `icudtl.dat` is the one the index was cut from.
fn data() -> Result<(), String> {
    let index = String::from_utf8(read(Path::new("glue/items.inc"))?).map_err(|e| e.to_string())?;
    let named = index
        .lines()
        .find_map(|line| line.strip_prefix("#define CONVEX_ICU_DATA_DIGEST \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or("glue/items.inc names no data digest")?;
    let pinned = hex(deno_core_icudata::ICU_DATA);
    if named != pinned {
        return Err(format!(
            "glue/items.inc was cut from icudtl.dat {named}, but Cargo.lock pins {pinned}; run node scripts/generate.ts"
        ));
    }
    Ok(())
}

/// ICU4C as V8 configures it where it changes behaviour, and without what no service of `Intl`
/// reaches: conversion, transliteration and file access (`glue/data.cpp` reads every item).
fn compile() {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .include(format!("{ICU}/source/common"))
        .include(format!("{ICU}/source/i18n"))
        .include("glue")
        .define("U_CONVEX_EMBEDDED", "1")
        .define("U_STATIC_IMPLEMENTATION", None)
        .define("U_CHARSET_IS_UTF8", "1")
        .define("U_ENABLE_DYLOAD", "0")
        .define("U_USING_ICU_NAMESPACE", "0")
        .define("U_DISABLE_RENAMING", "1")
        .define("U_HAVE_MMAP", "0")
        .define("UCONFIG_NO_CONVERSION", "1")
        .define("UCONFIG_NO_TRANSLITERATION", "1")
        .define("UCONFIG_NO_FILE_IO", "1")
        .define("UCONFIG_USE_WINDOWS_LCID_MAPPING_API", "0")
        .define("NDEBUG", None)
        .flag("-fno-exceptions")
        .flag_if_supported("-fvisibility=hidden")
        .flag_if_supported("-fvisibility-inlines-hidden")
        .flag_if_supported("-ffunction-sections")
        .flag_if_supported("-fdata-sections")
        .warnings(false)
        .extra_warnings(false);
    for (dir, implementation) in [
        ("common", "U_COMMON_IMPLEMENTATION"),
        ("i18n", "U_I18N_IMPLEMENTATION"),
    ] {
        let mut part = build.clone();
        part.define(implementation, None);
        part.files(sources(&format!("{ICU}/source/{dir}")));
        if dir == "common" {
            part.file(format!("{ICU}/source/stubdata/stubdata.cpp"));
        } else {
            part.files(sources("glue"));
        }
        part.compile(&format!("icu{dir}"));
    }
}

fn sources(dir: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "cpp"))
        .collect();
    files.sort();
    files
}
