//! The pack signature gate (`bench sign`): what verifying one manifest costs a device, counted in
//! allocations and bytes, for the three sections a pack holds and for ten times as many, and the
//! refusals a changed manifest meets, each of which must be `EMBEDDED_DEFINITION`
//! (`docs/laws/engine.md`, "Pack"). One JSON line a case.

use std::process::ExitCode;

use pack::{Digest, Key, Manifest, Section};
use serde_json::json;

const SEED: [u8; 32] = *b"the developer's signing key seed";
const OTHER: [u8; 32] = *b"a key the application never knew";

fn manifest(sections: usize) -> Option<Manifest> {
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
    Manifest::new(
        Digest::of(b"engine"),
        Digest::of(b"graph"),
        Digest::of(b"schema"),
        named,
    )
    .ok()
}

/// The code `bytes` meet when a device checks them under `key`: `None` when accepted.
fn refusal(bytes: &[u8], engine: &Digest, key: &Key) -> Option<&'static str> {
    match Manifest::decode(bytes, engine).and_then(|manifest| manifest.verify(key)) {
        Ok(()) => None,
        Err(error) => Some(error.code()),
    }
}

fn cost(sections: usize) -> Option<bool> {
    let mut unsigned = manifest(sections)?;
    let plain = unsigned.encode().len();
    unsigned.sign(&SEED);
    let key = *unsigned.key()?;
    let engine = unsigned.engine;
    let bytes = unsigned.encode();
    let (decoded, manifest) = crate::HEAP.measure(|| Manifest::decode(&bytes, &engine));
    let manifest = manifest.ok()?;
    let (verified, accepted) = crate::HEAP.measure(|| manifest.verify(&key));
    println!(
        "{}",
        json!({
            "case": "verify",
            "sections": sections,
            "bytes": { "unsigned": plain, "signed": bytes.len(), "before": plain - 1 },
            "decode": { "allocations": decoded.blocks, "bytes": decoded.allocated, "peak": decoded.peak },
            "verify": { "allocations": verified.blocks, "bytes": verified.allocated, "peak": verified.peak },
            "accepted": accepted.is_ok(),
        })
    );
    Some(accepted.is_ok())
}

fn refusals() -> Option<bool> {
    let mut signed = manifest(3)?;
    signed.sign(&SEED);
    let key = *signed.key()?;
    let engine = signed.engine;
    let bytes = signed.encode();
    let unsigned = manifest(3)?.encode();
    let mut other = manifest(3)?;
    other.sign(&OTHER);
    let foreign = other.encode();
    let mut section = bytes.clone();
    // The first section's digest: past the three digests, the count, and the name `app`.
    *section.get_mut(32 * 3 + 1 + 1 + 3)? ^= 1;
    let mut signature = bytes.clone();
    *signature.last_mut()? ^= 1;
    let mut named = bytes.clone();
    let at = bytes.len() - 64 - 32;
    named.get_mut(at..at + 32)?.copy_from_slice(&other.key()?.0);
    let cases = [
        ("tampered section", section.as_slice(), true),
        ("tampered signature", signature.as_slice(), true),
        ("key swapped in", named.as_slice(), true),
        ("unsigned", unsigned.as_slice(), true),
        ("another key's", foreign.as_slice(), true),
        ("intact", bytes.as_slice(), false),
    ];
    let mut held = true;
    for (case, bytes, refused) in cases {
        let code = refusal(bytes, &engine, &key);
        let expected = if refused {
            code == Some("EMBEDDED_DEFINITION")
        } else {
            code.is_none()
        };
        held &= expected;
        println!(
            "{}",
            json!({ "case": case, "code": code, "expected": expected })
        );
    }
    Some(held)
}

pub(crate) fn run() -> ExitCode {
    let held = [cost(3), cost(30), refusals()];
    if held.iter().all(|held| *held == Some(true)) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
