//! docs/spec/runtime/icu.yaml, Pinned

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

include!("../sources.rs");

/// docs/spec/runtime/icu.yaml, Pinned
const DATA: &str = "1cf67874b5a87a8363a86fb3f81e3cbbed54d389062dab8fb52308d5cf8c8612";

fn main() -> Result<(), String> {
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
            #[expect(clippy::unused_result_ok, reason = "writing to a String never fails")]
            write!(out, "{byte:02x}").ok();
            out
        })
}

/// docs/spec/runtime/icu.yaml, Pinned
fn data() -> Result<(), String> {
    let pinned = hex(deno_core_icudata::ICU_DATA);
    if pinned != DATA {
        return Err(format!(
            "Cargo.lock pins icudtl.dat {pinned}, but this crate is for {DATA}"
        ));
    }
    Ok(())
}

/// docs/spec/runtime/icu.yaml, Pinned
fn compile(icu: &Path) {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .include(icu.join("source/common"))
        .include(icu.join("source/i18n"))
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
