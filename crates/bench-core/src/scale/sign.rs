//! `sign <pack> [dir]`: the core's install of a pack under the key the application was built with
//! (docs/spec/runtime/pack/signing.yaml, Verify), over the bench application's pack, its manifest
//! re-signed here. Each case is placed as a host places a bundled pack, then installed through
//! `CoreInput::Install`:
//!
//! - `intact`: the manifest the key signed installs and a mutation of the pack runs;
//! - `unkeyed`: the same manifest installed by an application built without a key installs; the
//!   difference of its allocations from `intact`'s is what verifying costs an install;
//! - `tampered byte`, `stripped signature`, `another key`: a manifest with one byte of its module
//!   graph hash changed, the same manifest unsigned, and one another key signed are each refused
//!   `EMBEDDED_DEFINITION`, and a mutation called after the refusal answers that no pack is
//!   installed.
//!
//! Then one verification's allocations for the pack's sections and for ten times as many, and the
//! wall time of one verification, printed as a `sign` line beside the gates.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use binding::CallKind;
use pack::{Digest, Manifest, Section};
use value::{Object, Value};

use super::device::Driven;
use super::{flat, gate};
use crate::HEAP;

const SEED: [u8; 32] = *b"the developer's signing key seed";
const OTHER: [u8; 32] = *b"a key the application never knew";

/// The verifications one wall time is measured over.
const TIMED: u32 = 1_000;

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale sign <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    match cases(pack, &dir.join("sign")).and_then(|held| Ok(held && cost(pack)?)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// The manifest the packer wrote for `pack`, as it would be built with no key.
fn unsigned(pack: &str) -> Result<Manifest, String> {
    let bytes =
        std::fs::read(Path::new(pack).join("manifest")).map_err(|error| error.to_string())?;
    let read = Manifest::decode(&bytes, &runtime::ENGINE).map_err(|error| error.to_string())?;
    Manifest::new(
        read.engine,
        read.graph,
        read.schema,
        read.sections().to_vec(),
    )
    .map_err(|error| error.to_string())
}

fn hex(key: &pack::Key) -> String {
    Digest(key.0).hex()
}

/// What installing `manifest` over `pack` under `key` did: the core's refusal's code, or `None`,
/// whether a mutation of the pack then ran, and the install's allocations.
fn installed(
    pack: &str,
    dir: &Path,
    case: &str,
    manifest: &[u8],
    key: Option<String>,
) -> Result<(Option<String>, bool, u64), String> {
    let at = dir.join(case.replace(' ', "-"));
    std::fs::create_dir_all(&at).map_err(|error| error.to_string())?;
    let file = at.join("manifest");
    std::fs::write(&file, manifest).map_err(|error| error.to_string())?;
    let (mut driven, root) =
        Driven::prepared(pack, Some(&file), &at.join("device"), false, &|_| Ok(()))?;
    let (usage, refused) = HEAP.measure(|| driven.install(root, key, Vec::new()));
    let refused = refused?;
    let ran = driven
        .call(
            CallKind::Mutation,
            "notes:create",
            &Value::Object(Object::new()),
        )
        .map(|returned| returned.is_some());
    let ran = match ran {
        Ok(ran) => ran,
        Err(message) if message.contains("the application's pack is not installed") => false,
        Err(message) => return Err(message),
    };
    Ok((refused.and_then(|failure| failure.code), ran, usage.blocks))
}

fn cases(pack: &str, dir: &Path) -> Result<bool, String> {
    std::fs::remove_dir_all(dir).ok();
    let plain = unsigned(pack)?;
    let mut signed = unsigned(pack)?;
    signed.sign(&SEED);
    let key = signed
        .key()
        .map(hex)
        .ok_or("the signed manifest names no key")?;
    let mut other = unsigned(pack)?;
    other.sign(&OTHER);
    let intact = signed.encode();
    let mut tampered = intact.clone();
    // The module graph hash's first byte, past the engine's digest.
    *tampered
        .get_mut(32)
        .ok_or("a manifest shorter than its digests")? ^= 1;
    let cases: [(&str, &[u8], Option<&str>, bool); 5] = [
        ("intact", &intact, Some(&key), true),
        ("unkeyed", &intact, None, true),
        ("tampered byte", &tampered, Some(&key), false),
        ("stripped signature", &plain.encode(), Some(&key), false),
        ("another key", &other.encode(), Some(&key), false),
    ];
    let mut held = true;
    let mut blocks = (0, 0);
    for (case, manifest, key, installs) in cases {
        let (code, ran, allocations) =
            installed(pack, dir, case, manifest, key.map(str::to_owned))?;
        match case {
            "intact" => blocks.0 = allocations,
            "unkeyed" => blocks.1 = allocations,
            _ => {}
        }
        let pass = if installs {
            code.is_none() && ran
        } else {
            code.as_deref() == Some("EMBEDDED_DEFINITION") && !ran
        };
        held &= pass;
        let bound = if installs { "= 1" } else { "= 0" };
        let count = u64::from(ran);
        println!(
            "{}",
            gate(
                "pack signature",
                &format!("{case} installs and runs"),
                "installs",
                (1, 1),
                (count, count),
                bound,
                pass
            )
        );
        if !pass {
            eprintln!(
                "{case}: refused {}, a mutation ran: {ran}",
                code.as_deref().unwrap_or("nothing")
            );
        }
    }
    println!(
        "sign {{\"case\":\"install\",\"allocations\":{{\"keyed\":{},\"unkeyed\":{}}}}}",
        blocks.0, blocks.1
    );
    Ok(held)
}

/// A manifest of `sections` sections of the bench pack's sizes, signed.
fn synthetic(sections: usize) -> Option<Manifest> {
    let named = (0..sections)
        .map(|at| {
            let name = match at {
                0 => "app".to_owned(),
                1 => "icu".to_owned(),
                2 => "shim".to_owned(),
                _ => format!("section{at}"),
            };
            Section::new(&name, Digest::of(name.as_bytes()), 600_000)
        })
        .collect::<Option<Vec<_>>>()?;
    let mut manifest = Manifest::new(
        Digest::of(b"engine"),
        Digest::of(b"graph"),
        Digest::of(b"schema"),
        named,
    )
    .ok()?;
    manifest.sign(&SEED);
    Some(manifest)
}

fn cost(pack: &str) -> Result<bool, String> {
    let mut verified = [0; 2];
    for (slot, sections) in verified.iter_mut().zip([3, 30]) {
        let manifest = synthetic(sections).ok_or("no synthetic manifest")?;
        let key = *manifest.key().ok_or("no key")?;
        let (usage, accepted) = HEAP.measure(|| manifest.verify(&key));
        accepted.map_err(|error| error.to_string())?;
        *slot = usage.blocks;
    }
    let held = flat(
        "pack signature",
        "verify allocations",
        "allocations",
        3,
        verified[0],
        verified[1],
    );
    let mut signed = unsigned(pack)?;
    signed.sign(&SEED);
    let key = *signed.key().ok_or("no key")?;
    let started = Instant::now();
    for _ in 0..TIMED {
        signed.verify(&key).map_err(|error| error.to_string())?;
    }
    let micros = started.elapsed().as_secs_f64() * 1e6 / f64::from(TIMED);
    println!(
        "sign {{\"case\":\"verify\",\"sections\":{},\"manifest\":{},\"micros\":{micros:.1}}}",
        signed.sections().len(),
        signed.encode().len()
    );
    Ok(held)
}
