//! Checks the pinned data against its digest, then compiles ICU4C and the glue for a native
//! target.
//!
//! ICU4C 77.1's `common`, `i18n` and `stubdata` sources, with `convex-embedded.patch` applied,
//! are fetched by `scripts/build.ts sources` (`scripts/sources.ts` pins the release's digest). The
//! `icudtl.dat` `Cargo.lock` pins must be the one with [`DATA`]'s digest: Convex's own, which a
//! new ICU pin replaces together with this crate's sources.
//!
//! A WebAssembly target compiles nothing here: the browser loads ICU4C as a module of its own,
//! which `scripts/build.ts` builds from the same sources.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

include!("../sources.rs");

/// The SHA-256 of Convex's `icudtl.dat` (`deno_core_icudata` 0.77.0: ICU 77, Chromium's filter,
/// tz 2025b).
const DATA: &str = "1cf67874b5a87a8363a86fb3f81e3cbbed54d389062dab8fb52308d5cf8c8612";

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=glue");
    println!("cargo:rustc-env=CONVEX_ICU_DATA={DATA}");
    data()?;
    if std::env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|family| family == "wasm") {
        return Ok(());
    }
    compile(&source("icu4c-77.1")?);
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

/// The pinned `icudtl.dat` is Convex's.
fn data() -> Result<(), String> {
    let pinned = hex(deno_core_icudata::ICU_DATA);
    if pinned != DATA {
        return Err(format!(
            "Cargo.lock pins icudtl.dat {pinned}, but this crate is for {DATA}"
        ));
    }
    Ok(())
}

/// ICU4C as V8 configures it where it changes behaviour, and without what no service of `Intl`
/// reaches: conversion, transliteration and file access (`glue/data.cpp` reads every item).
fn compile(icu: &Path) {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .include(icu.join("source/common"))
        .include(icu.join("source/i18n"))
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
        part.files(sources(&icu.join("source").join(dir)));
        if dir == "common" {
            part.file(icu.join("source/stubdata/stubdata.cpp"));
        } else {
            part.files(sources(Path::new("glue")));
        }
        part.compile(&format!("icu{dir}"));
    }
}

fn sources(dir: &Path) -> Vec<PathBuf> {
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
