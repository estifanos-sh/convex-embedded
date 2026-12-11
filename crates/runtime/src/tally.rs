//! The bench's interpreter tally, never in a shipped build (`tools/build.ts` refuses the `tally`
//! feature): the bytecode instructions QuickJS dispatched by the file of the function that ran
//! them, and the values and bytes the codec carried between QuickJS and Rust.

use std::cell::RefCell;
use std::ffi::CStr;

use rustc_hash::FxHashMap;

use crate::sys::{self, JSContext};

/// What ran and crossed since the last [`taken`].
#[derive(Clone, Debug, Default)]
pub struct Tally {
    /// Bytecode instructions dispatched, by the file of the function that ran them.
    pub ops: FxHashMap<String, u64>,
    /// Bytecode instructions dispatched, by `file:function:line:column` of the function that ran them.
    pub functions: FxHashMap<String, u64>,
    /// Values built into QuickJS from bytes: a run's arguments, each port answer and row.
    pub built: u64,
    pub built_bytes: u64,
    /// Values encoded out of QuickJS into bytes: each port call's argument, each result.
    pub encoded: u64,
    pub encoded_bytes: u64,
}

#[derive(Default)]
struct Counting {
    tally: Tally,
    /// Each file atom's name, keyed by the context that holds the atom.
    names: FxHashMap<(usize, u32), String>,
    counts: FxHashMap<(usize, u32, u32, i32, i32), u64>,
}

thread_local! {
    static COUNTING: RefCell<Counting> = RefCell::new(Counting::default());
}

/// Called by the tally build's dispatch before every bytecode instruction.
#[unsafe(no_mangle)]
extern "C" fn convex_embedded_tally(
    ctx: *mut JSContext,
    filename: u32,
    name: u32,
    line: i32,
    column: i32,
) {
    COUNTING.with_borrow_mut(|counting| {
        *counting
            .counts
            .entry((ctx as usize, filename, name, line, column))
            .or_default() += 1;
        for atom in [filename, name] {
            counting
                .names
                .entry((ctx as usize, atom))
                .or_insert_with(|| {
                    // SAFETY: the atom is a live function's file or name in `ctx`.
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
    COUNTING.with_borrow_mut(|counting| {
        counting.tally.built += 1;
        counting.tally.built_bytes += bytes as u64;
    });
}

pub(crate) fn encoded(bytes: usize) {
    COUNTING.with_borrow_mut(|counting| {
        counting.tally.encoded += 1;
        counting.tally.encoded_bytes += bytes as u64;
    });
}

/// What ran and crossed on this thread since the last call, which starts the count again.
#[must_use]
pub fn taken() -> Tally {
    COUNTING.with_borrow_mut(|counting| {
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
