//! A memory's `buffer`: an `ArrayBuffer` over wasmi's linear memory itself, never a copy, which
//! wasmi moves when the memory grows. Each buffer handed to JavaScript is held here until its
//! memory moves or changes size, when it is detached before any JavaScript runs again, as V8
//! detaches a grown memory's buffer: no `ArrayBuffer` ever reaches memory wasmi freed.

use std::ptr;

use crate::native::Fault;
use crate::sys::{self, JSContext, JSValue};

use wasmi::{Global, StoreContextMut, Val};

use super::{Host, Wasm};

/// A buffer handed out over `memory`'s bytes at `data`, `len` long.
pub(super) struct View {
    memory: u32,
    data: *mut u8,
    len: usize,
    /// A reference the view owns, freed when it is detached.
    buffer: JSValue,
}

impl Wasm {
    /// `memory`'s buffer: the one handed out while the memory has not moved, else a new one.
    pub(super) fn buffer(&mut self, ctx: *mut JSContext, memory: u32) -> Result<JSValue, Fault> {
        self.refresh(ctx);
        if let Some(view) = self.views.iter().find(|view| view.memory == memory) {
            // SAFETY: the view owns a reference to its live buffer.
            return Ok(unsafe { sys::JS_DupValue(ctx, view.buffer) });
        }
        let entity = *self
            .memories
            .get(usize::try_from(memory).unwrap_or(usize::MAX))
            .ok_or_else(super::value::missing)?;
        let mut store = self.store();
        clear(&mut store, self.grown.get(&memory));
        let (data, len) = (entity.data_ptr(&store), entity.data_size(&store));
        // SAFETY: `data` holds `len` bytes of the memory, live until it grows, when `refresh`
        // detaches this buffer; without a realloc function QuickJS never frees or resizes them.
        let buffer = unsafe {
            sys::JS_NewArrayBuffer(ctx, data, len, 0, ptr::null(), ptr::null_mut(), false)
        };
        if buffer.is_exception() {
            return Err(Fault::Pending);
        }
        self.views.push(View {
            memory,
            data,
            len,
            // SAFETY: `buffer` is live; the view keeps its own reference.
            buffer: unsafe { sys::JS_DupValue(ctx, buffer) },
        });
        Ok(buffer)
    }

    /// Detaches every buffer whose memory moved, changed size, or ran a `memory.grow` since it
    /// was handed out. Called whenever WebAssembly hands control back to JavaScript.
    pub(super) fn refresh(&mut self, ctx: *mut JSContext) {
        let mut store = self.store();
        let memories = &self.memories;
        let grown = &self.grown;
        self.views.retain(|view| {
            let current = memories
                .get(usize::try_from(view.memory).unwrap_or(usize::MAX))
                .map(|memory| (memory.data_ptr(&store), memory.data_size(&store)));
            let flags = grown.get(&view.memory);
            let ran = flags.is_some_and(|flags| {
                flags
                    .iter()
                    .any(|flag| flag.get(&store).i32().is_some_and(|set| set != 0))
            });
            if current == Some((view.data, view.len)) && !ran {
                return true;
            }
            clear(&mut store, flags);
            detach(ctx, view.buffer);
            false
        });
    }

    /// Detaches `memory`'s buffer, as growing a memory from JavaScript does even by nothing.
    pub(super) fn release(&mut self, ctx: *mut JSContext, memory: u32) {
        self.views.retain(|view| {
            if view.memory != memory {
                return true;
            }
            detach(ctx, view.buffer);
            false
        });
    }

    /// Detaches and frees every buffer handed out, before the context is freed.
    pub(super) fn close(&mut self, ctx: *mut JSContext) {
        for view in self.views.drain(..) {
            detach(ctx, view.buffer);
        }
    }

    /// Whether `buffer` is a memory's, which no `transfer` may move, as V8 refuses to.
    pub(super) fn holds(&self, buffer: JSValue) -> bool {
        buffer.is_object()
            && self
                .views
                .iter()
                .any(|view| view.buffer.ptr() == buffer.ptr())
    }
}

/// Clears the [`super::shape::grown`] globals of a memory whose buffer is made or detached.
fn clear(store: &mut StoreContextMut<'_, Host>, flags: Option<&Vec<Global>>) {
    for flag in flags.into_iter().flatten() {
        if flag.set(&mut *store, Val::I32(0)).is_err() {
            return;
        }
    }
}

fn detach(ctx: *mut JSContext, buffer: JSValue) {
    // SAFETY: the view owned this reference to a live buffer, released here once.
    unsafe {
        sys::JS_DetachArrayBuffer(ctx, buffer);
        sys::JS_FreeValue(ctx, buffer);
    }
}
