//! docs/engineering/shape.yaml, Engines

use std::cell::RefCell;

use value::{Reader, Value, Writer as Bytes};

use crate::chunk::fold::correct::correct;
use crate::chunk::fold::stored;
use crate::codec::Writers;
use crate::windows::streamed;
use crate::{Edit, Error, Kind};

const CORRECT: u8 = 8;
const CHUNKS: u8 = 9;
const CHANGES: u8 = 10;
const WINDOWS: u8 = 11;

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
            Err(error) => failed(&error, matches!(input.first(), Some(&(CORRECT | CHANGES)))),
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown() -> Error {
    Error::invalid("a call the engine does not answer")
}

fn answered(input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut reader = Reader::new(input);
    let verb = reader.byte()?;
    let mut out = Bytes::new();
    out.byte(ANSWERED);
    match verb {
        CORRECT => correct(&kind(&mut reader)?, &mut reader, &mut out)?,
        CHUNKS => stored::write(kind, &mut reader, &mut out)?,
        CHANGES => changes(&mut reader, &mut out)?,
        WINDOWS => windows(&mut reader, &mut out)?,
        _ => return Err(unknown()),
    }
    Ok(out.finish())
}

fn changes(reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let kind = kind(reader)?;
    let base = Value::read(reader)?;
    let written = Value::read(reader)?;
    let (mut ids, mut edits, mut count) = (Writers::default(), Bytes::new(), 0);
    crate::prose::prose(&kind, &base, &written, &mut |change| {
        count += 1;
        Edit {
            path: Vec::new(),
            change,
        }
        .write(&mut edits, &mut ids);
    })?;
    out.count(count);
    out.raw(&edits.finish());
    Ok(())
}

fn windows(reader: &mut Reader<'_>, out: &mut Bytes) -> Result<(), Error> {
    let (base, written) = (reader.str()?, reader.str()?);
    let cuts = streamed(&|| Box::new(base.chars()), &written).0;
    out.count(cuts.len());
    for cut in cuts {
        for at in [cut.from, cut.to, cut.at, cut.len] {
            out.u32(u32::try_from(at).map_err(|_| unknown())?);
        }
    }
    Ok(())
}

fn kind(reader: &mut Reader<'_>) -> Result<Kind, Error> {
    Ok(match reader.byte()? {
        0 => Kind::Value,
        1 => Kind::Text,
        2 => Kind::Rich,
        3 => Kind::List(Box::new(kind(reader)?)),
        4 => Kind::Tree(Box::new(kind(reader)?)),
        5 => {
            let count = reader.count()?;
            let mut fields = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let name = reader.str()?;
                fields.push((name, kind(reader)?));
            }
            Kind::Map(fields)
        }
        6 => Kind::Set,
        7 => Kind::Count,
        8 => Kind::Cell,
        _ => return Err(unknown()),
    })
}
