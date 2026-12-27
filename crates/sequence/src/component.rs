//! docs/engineering/shape.yaml, Engines

use std::cell::RefCell;

use value::{Reader, Value, Writer as Bytes};

use crate::chunk::fold::assign;
use crate::error::Error;

pub(crate) mod correct;
pub(crate) mod laid;
pub(crate) mod listed;
mod render;
mod rows;
pub(crate) mod state;
mod wire;
mod write;

use wire::Handed;

const CORRECT: u8 = 8;
const ASSIGN: u8 = 13;
const WRITE: u8 = 14;
const RENDER: u8 = 15;
const LAID: u8 = 16;
const LISTED: u8 = 17;
const ROWS: u8 = 18;

const ANSWERED: u8 = 0;
const INVARIANT: u8 = 1;
const LIMITED: u8 = 2;
const INVALID: u8 = 3;

/// docs/spec/principles.yaml, Typed
#[cfg(target_family = "wasm")]
mod heap {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicBool, Ordering};

    static FULL: AtomicBool = AtomicBool::new(false);

    struct Heap;

    fn marked(at: *mut u8) -> *mut u8 {
        if at.is_null() {
            FULL.store(true, Ordering::Relaxed);
        }
        at
    }

    // SAFETY: docs/spec/principles.yaml, Typed
    unsafe impl GlobalAlloc for Heap {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY: docs/spec/principles.yaml, Typed
            marked(unsafe { System.alloc(layout) })
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: docs/spec/principles.yaml, Typed
            marked(unsafe { System.alloc_zeroed(layout) })
        }

        unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            // SAFETY: docs/spec/principles.yaml, Typed
            marked(unsafe { System.realloc(at, layout, size) })
        }

        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            // SAFETY: docs/spec/principles.yaml, Typed
            unsafe { System.dealloc(at, layout) }
        }
    }

    #[global_allocator]
    static HEAP: Heap = Heap;

    #[unsafe(no_mangle)]
    pub(super) extern "C" fn full() -> u32 {
        u32::from(FULL.load(Ordering::Relaxed))
    }
}

#[derive(Default)]
struct Instance {
    buffer: Vec<u8>,
}

thread_local! {
    static INSTANCE: RefCell<Instance> = RefCell::new(Instance::default());
}

#[unsafe(no_mangle)]
pub extern "C" fn room(len: usize) -> *mut u8 {
    INSTANCE.with_borrow_mut(|instance| {
        instance.buffer.clear();
        instance.buffer.resize(len, 0);
        instance.buffer.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn call() -> *const u8 {
    INSTANCE.with_borrow_mut(|instance| {
        let input = std::mem::take(&mut instance.buffer);
        let mut answer = match answered(&input) {
            Ok(answer) => answer,
            Err(error) => failed(
                &error,
                matches!(input.first(), Some(&(CORRECT | RENDER | ASSIGN))),
            ),
        };
        let length = u32::try_from(answer.len()).unwrap_or(u32::MAX);
        answer.splice(0..0, length.to_le_bytes());
        instance.buffer = answer;
        instance.buffer.as_ptr()
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: &Error, corrected: bool) -> Vec<u8> {
    let mut out = Bytes::new();
    out.byte(match error {
        Error::Limit(_) => LIMITED,
        Error::Invalid(_) if corrected => INVALID,
        _ => INVARIANT,
    });
    out.str(&error.to_string());
    out.finish()
}

fn answered(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut reader = Reader::new(input);
    let verb = reader.byte()?;
    let mut out = Bytes::new();
    out.byte(ANSWERED);
    let reader = &mut reader;
    match verb {
        CORRECT => correct::Correct::read(reader)?.answer(Handed::read(reader)?, &mut out)?,
        WRITE => write::Write::read(reader)?.answer(Handed::read(reader)?, &mut out)?,
        RENDER => render::Render::read(reader)?.answer(Handed::read(reader)?, &mut out)?,
        LAID => laid::Lay::read(reader)?.answer(&mut out)?,
        LISTED => listed::Ask::read(reader)?.answer(Handed::read(reader)?, &mut out)?,
        ROWS => rows::Query::read(reader)?.answer()?.write(&mut out)?,
        ASSIGN => {
            let kind = wire::kind(reader)?;
            assign(&kind, &Value::read(reader)?)?.write(&mut out);
        }
        _ => return Err(wire::unknown()),
    }
    Ok(out.finish())
}
