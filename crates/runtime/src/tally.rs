//! docs/spec/runtime/engine.yaml, Polled, Built, Encoded

use std::cell::RefCell;
use std::ffi::CStr;

use rustc_hash::FxHashMap;

use crate::sys::{self, JSContext};

/// docs/spec/runtime/engine.yaml, Polled, Built, Encoded
#[derive(Clone, Debug, Default)]
pub struct Tally {
    /// docs/spec/runtime/engine.yaml, Polled
    pub ops: FxHashMap<String, u64>,
    /// docs/spec/runtime/engine.yaml, Polled
    pub functions: FxHashMap<String, u64>,
    /// docs/spec/runtime/engine.yaml, Built
    pub built: u64,
    pub built_bytes: u64,
    /// docs/spec/runtime/engine.yaml, Encoded
    pub encoded: u64,
    pub encoded_bytes: u64,
}

#[derive(Default)]
struct Ledger {
    tally: Tally,
    /// docs/spec/runtime/engine.yaml, Polled
    names: FxHashMap<(usize, u32), String>,
    counts: FxHashMap<(usize, u32, u32, i32, i32), u64>,
}

thread_local! {
    static LEDGER: RefCell<Ledger> = RefCell::new(Ledger::default());
}

/// docs/spec/runtime/engine.yaml, Polled
#[unsafe(no_mangle)]
extern "C" fn convex_embedded_tally(
    ctx: *mut JSContext,
    filename: u32,
    name: u32,
    line: i32,
    column: i32,
) {
    LEDGER.with_borrow_mut(|counting| {
        *counting
            .counts
            .entry((ctx as usize, filename, name, line, column))
            .or_default() += 1;
        for atom in [filename, name] {
            counting
                .names
                .entry((ctx as usize, atom))
                .or_insert_with(|| {
                    // SAFETY: docs/spec/runtime/engine.yaml, Freed
                    unsafe {
                        let mut len = 0;
                        let text = sys::JS_AtomToCStringLen(ctx, &raw mut len, atom);
                        let name = if text.is_null() {
                            "?".to_owned()
                        } else {
                            CStr::from_ptr(text).to_string_lossy().into_owned()
                        };
                        sys::JS_FreeCString(ctx, text);
                        name
                    }
                });
        }
    });
}

pub(crate) fn built(bytes: usize) {
    LEDGER.with_borrow_mut(|counting| {
        counting.tally.built += 1;
        counting.tally.built_bytes += bytes as u64;
    });
}

pub(crate) fn encoded(bytes: usize) {
    LEDGER.with_borrow_mut(|counting| {
        counting.tally.encoded += 1;
        counting.tally.encoded_bytes += bytes as u64;
    });
}

/// docs/spec/runtime/engine.yaml, Polled, Built, Encoded
#[must_use]
pub fn taken() -> Tally {
    LEDGER.with_borrow_mut(|counting| {
        let mut tally = std::mem::take(&mut counting.tally);
        for ((ctx, file, name, line, column), count) in counting.counts.drain() {
            let named = |atom| {
                counting
                    .names
                    .get(&(ctx, atom))
                    .cloned()
                    .unwrap_or_else(|| "?".to_owned())
            };
            let file = named(file);
            *tally
                .functions
                .entry(format!("{file}:{}:{line}:{column}", named(name)))
                .or_default() += count;
            *tally.ops.entry(file).or_default() += count;
        }
        tally
    })
}
