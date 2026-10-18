//! `WebAssembly`, as Convex's runtime (V8) defines it, run by wasmi: an interpreter, since iOS
//! forbids the JIT V8 compiles WebAssembly with. The shim
//! (`packages/embedded/src/device/globals/wasm/`) keeps the JS API's objects and their
//! conversions; each names an entity here by its handle, an index into its kind's table:
//! modules, instances, functions, memories, tables and globals. wasmi never frees an entity
//! before its store, which lives as long as the engine, so neither does this.
//!
//! WebAssembly counts toward a run's execution budget: wasmi's fuel, one unit an executed
//! operator, converts to the budget's polls at [`FUEL_PER_POLL`], and a run out of fuel ends with
//! Convex's timeout as one past its polls does.

mod host;
mod shape;
mod value;
mod view;

use std::ffi::CStr;
use std::ptr::NonNull;

use rustc_hash::FxHashMap;
use wasmi::{
    AsContextMut, Caller, Config, Engine, Extern, ExternRef, ExternType, Func, FuncType, Global,
    Instance, Memory, MemoryType, Mutability, Store, StoreContextMut, Table, TableType, TrapCode,
    Val, ValType,
};

use crate::engine::state;
use crate::native::{Call, Entry, Fault, Text};
use crate::sys::{self, JSContext, JSValue};

use self::host::Thrown;
use self::shape::{grown, hidden, Compiled, Kind, Offset, CAUSE, DIVISION, REMAINDER};
use self::value::{element, index, missing, names, types};
use self::view::View;

/// wasmi fuel that matches one of QuickJS's interrupt polls in time on V8.
///
/// Derived as [`crate::budget::POLLS_PER_SECOND`] was, the median of five handler-shaped workloads (a
/// counting loop, FNV hashing of memory, recursive Fibonacci, a floating-point loop, an
/// insertion sort), each timed in Node 24 (V8 13.6, at its optimizing tier) on an Apple M5 Max
/// and its fuel counted in wasmi 2.0 over the same iterations: 107 to 746 fuel per poll, median
/// 126. V8 compiles WebAssembly to machine code, so its rate is the workload's, not the
/// interpreter's: wasmi spends about 2.4 seconds on a second of V8's work.
const FUEL_PER_POLL: u64 = 126;

/// The calls WebAssembly may nest, about V8's for a small function with Convex's 2 MiB stack
/// (`--stack-size=2048`): 29,906 for one with one parameter and one result.
const MAX_DEPTH: usize = 30_000;

/// The value stack's limit in bytes: room for [`MAX_DEPTH`] frames of a few dozen values each.
const MAX_STACK: usize = 16 << 20;

/// A memory's page, in bytes.
const PAGE: u64 = 65_536;

/// V8's limit on a 32-bit memory's pages (`kV8MaxWasmMemory32Pages`), 4 GiB.
const MAX_PAGES: u64 = 65_536;

pub(crate) const ENTRIES: &[Entry] = &[
    entry(c"validate", 1, validate),
    entry(c"compile", 1, compile),
    entry(c"imports", 1, imports),
    entry(c"exports", 1, exports),
    entry(c"sections", 2, sections),
    entry(c"instantiate", 3, instantiate),
    entry(c"exported", 1, exported),
    entry(c"host", 3, host),
    entry(c"signature", 1, signature),
    entry(c"name", 1, name),
    entry(c"call", 3, call),
    entry(c"memory", 2, memory),
    entry(c"buffer", 1, buffer),
    entry(c"grow", 2, grow),
    entry(c"pages", 1, pages),
    entry(c"table", 4, table),
    entry(c"element", 1, element_type),
    entry(c"length", 1, table_length),
    entry(c"get", 2, table_get),
    entry(c"set", 3, table_set),
    entry(c"extend", 3, table_grow),
    entry(c"global", 3, global),
    entry(c"kind", 1, global_kind),
    entry(c"read", 1, global_read),
    entry(c"write", 2, global_write),
    entry(c"holds", 1, holds),
];

const fn entry(
    name: &'static CStr,
    length: i32,
    native: fn(&mut Call<'_>) -> Result<JSValue, Fault>,
) -> Entry {
    Entry {
        name,
        length,
        native,
    }
}

/// What the `wasm` natives keep for the engine's life, made on first use.
#[derive(Default)]
pub(crate) struct State {
    wasm: Option<Box<Wasm>>,
}

impl State {
    /// Detaches and frees the buffer of every memory handed out, before `ctx` is freed.
    pub(crate) fn close(&mut self, ctx: *mut JSContext) {
        if let Some(mut wasm) = self.wasm.take() {
            wasm.close(ctx);
        }
    }
}

/// The store's data: the context, and the shim's dispatcher a host function calls through,
/// which the native that entered WebAssembly passes.
#[derive(Clone, Copy)]
pub(super) struct Host {
    ctx: *mut JSContext,
    dispatch: JSValue,
}

pub(super) struct Wasm {
    engine: Engine,
    /// Boxed apart from the tables, which natives reach while wasmi holds the store.
    store: NonNull<Store<Host>>,
    /// The `Caller` of each host function on the stack, innermost last: while one runs, wasmi
    /// holds the store, and every native reaches it through the innermost caller.
    callers: Vec<NonNull<Caller<'static, Host>>>,
    modules: Vec<Compiled>,
    instances: Vec<Placed>,
    funcs: Funcs,
    memories: Vec<Memory>,
    tables: Vec<Table>,
    globals: Vec<Global>,
    /// The `externref` of each value the shim lends WebAssembly, by its index there.
    externs: Vec<ExternRef>,
    views: Vec<View>,
    /// The [`CAUSE`] global of each instance whose module divides.
    causes: Vec<Global>,
    /// The [`grown`] globals of each memory, by its handle, that a module's `memory.grow` grows.
    grown: FxHashMap<u32, Vec<Global>>,
}

/// The functions handed to JavaScript, each once: wasmi's handles have no equality, so a
/// function is known again by its handle's `Debug` text, which names its slot in the store.
#[derive(Default)]
struct Funcs {
    items: Vec<Func>,
    /// Each function's index in the module that exports it first, its JavaScript `name`.
    names: Vec<Option<u32>>,
    keys: FxHashMap<Box<str>, u32>,
}

impl Funcs {
    fn get(&self, handle: u32) -> Option<Func> {
        self.items.get(at(handle)).copied()
    }

    fn key(func: Func) -> String {
        format!("{func:?}")
    }

    fn handle(&mut self, func: Func) -> u32 {
        let key = Self::key(func);
        if let Some(handle) = self.keys.get(key.as_str()) {
            return *handle;
        }
        let handle = push(&mut self.items, func);
        self.names.push(None);
        self.keys.insert(key.into_boxed_str(), handle);
        handle
    }
}

/// An instance, its module, and the handle of each of its exports in the module's order.
struct Placed {
    instance: Instance,
    module: u32,
    exports: Vec<u32>,
}

/// What entering WebAssembly changed, which leaving restores.
struct Entered {
    dispatch: JSValue,
    /// The fuel set when this entry is the outermost, which its leave charges.
    fuel: Option<u64>,
}

impl Wasm {
    fn new(ctx: *mut JSContext) -> Self {
        let mut config = Config::default();
        config.consume_fuel(true);
        config.set_max_recursion_depth(MAX_DEPTH);
        config.set_max_stack_height(MAX_STACK);
        let engine = Engine::new(&config);
        let store = Box::new(Store::new(
            &engine,
            Host {
                ctx,
                dispatch: JSValue::UNDEFINED,
            },
        ));
        Self {
            engine,
            store: NonNull::from(Box::leak(store)),
            callers: Vec::new(),
            modules: Vec::new(),
            instances: Vec::new(),
            funcs: Funcs::default(),
            memories: Vec::new(),
            tables: Vec::new(),
            globals: Vec::new(),
            externs: Vec::new(),
            views: Vec::new(),
            causes: Vec::new(),
            grown: FxHashMap::default(),
        }
    }

    /// The engine's `Wasm`, made on first use.
    fn of<'a>(ctx: *mut JSContext) -> &'a mut Self {
        state(ctx)
            .natives
            .wasm
            .wasm
            .get_or_insert_with(|| Box::new(Self::new(ctx)))
    }

    /// The store, or the innermost host function's caller while one runs.
    ///
    /// The context answered must be dropped before another is made: wasmi's executor is
    /// suspended in the host call the innermost caller belongs to, and only that caller (or the
    /// store, when none runs) reaches the store meanwhile.
    fn store<'a>(&self) -> StoreContextMut<'a, Host> {
        match self.callers.last() {
            // SAFETY: the caller lives on the stack of the host function that pushed it, which
            // pops it before returning; nothing else reaches the store while it runs.
            Some(caller) => unsafe { (*caller.as_ptr()).as_context_mut() },
            // SAFETY: the store is owned here and freed only when this drops; no host function
            // runs, so wasmi holds no borrow of it.
            None => unsafe { (*self.store.as_ptr()).as_context_mut() },
        }
    }

    fn context(&mut self) -> StoreContextMut<'_, Host> {
        self.store()
    }

    /// Sets the dispatcher a host function calls through, and the run's fuel when no
    /// WebAssembly is on the stack.
    fn enter(&mut self, ctx: *mut JSContext, dispatch: JSValue) -> Entered {
        let outermost = self.callers.is_empty();
        let fuel = outermost.then(|| state(ctx).segment.left(ctx).saturating_mul(FUEL_PER_POLL));
        let mut store = self.store();
        let previous = std::mem::replace(&mut store.data_mut().dispatch, dispatch);
        let fuel = fuel.filter(|fuel| store.set_fuel(*fuel).is_ok());
        Entered {
            dispatch: previous,
            fuel,
        }
    }

    /// Restores what `enter` changed, charges the fuel spent, and detaches the buffers of every
    /// memory that moved.
    fn leave(&mut self, ctx: *mut JSContext, entered: &Entered) {
        let mut store = self.store();
        store.data_mut().dispatch = entered.dispatch;
        if let Some(fuel) = entered.fuel {
            let left = store.get_fuel().unwrap_or(0);
            state(ctx)
                .segment
                .charge(fuel.saturating_sub(left).div_ceil(FUEL_PER_POLL));
        }
        self.refresh(ctx);
    }

    fn module(&self, call: &Call<'_>, arg: usize) -> Result<&Compiled, Fault> {
        self.modules.get(at(index(call, arg)?)).ok_or_else(missing)
    }

    fn memory(&self, call: &Call<'_>, arg: usize) -> Result<(u32, Memory), Fault> {
        let handle = index(call, arg)?;
        let memory = self.memories.get(at(handle)).copied().ok_or_else(missing)?;
        Ok((handle, memory))
    }

    fn table(&self, call: &Call<'_>, arg: usize) -> Result<Table, Fault> {
        self.tables
            .get(at(index(call, arg)?))
            .copied()
            .ok_or_else(missing)
    }

    fn global(&self, call: &Call<'_>, arg: usize) -> Result<Global, Fault> {
        self.globals
            .get(at(index(call, arg)?))
            .copied()
            .ok_or_else(missing)
    }

    fn func(&mut self, func: Func) -> u32 {
        self.funcs.handle(func)
    }

    /// A function's index in the first instance that has it, found once by its [`hidden`]
    /// export.
    fn name(&mut self, handle: u32, func: Func) -> Option<u32> {
        if let Some(known) = self.funcs.names.get(at(handle)).copied().flatten() {
            return Some(known);
        }
        let key = Funcs::key(func);
        let store = self.store();
        let found = self.instances.iter().find_map(|placed| {
            let funcs = self.modules.get(at(placed.module))?.shape.funcs;
            (0..funcs).find(|index| {
                placed
                    .instance
                    .get_func(&store, &hidden(*index))
                    .is_some_and(|candidate| Funcs::key(candidate) == key)
            })
        })?;
        if let Some(name) = self.funcs.names.get_mut(at(handle)) {
            *name = Some(found);
        }
        Some(found)
    }

    /// V8's text for the first active segment that does not fit its table or memory, which V8
    /// checks before it initializes any (`InstanceBuilder::LoadTableSegments`,
    /// `LoadDataSegments`); a segment whose offset is computed is left to wasmi.
    fn segments(&self, compiled: &Compiled, imported: &[Vec<u32>; 4]) -> Option<String> {
        let store = self.store();
        let shape = &compiled.shape;
        let offset = |offset: Offset| -> Option<u64> {
            match offset {
                Offset::Constant(value) => Some(value),
                Offset::Computed => None,
                Offset::Global(index) => {
                    let handle = imported[3].get(at(index))?;
                    match self.globals.get(at(*handle))?.get(&store) {
                        Val::I32(value) => Some(u64::from(value.cast_unsigned())),
                        Val::I64(value) => Some(value.cast_unsigned()),
                        _ => None,
                    }
                }
            }
        };
        let size = |sizes: &[u64], handles: &[u32], target: u32, table: bool| -> Option<u64> {
            match handles.get(at(target)) {
                Some(handle) if table => Some(self.tables.get(at(*handle))?.size(&store)),
                Some(handle) => Some(self.memories.get(at(*handle))?.size(&store) * PAGE),
                None => {
                    let defined = sizes.get(at(target) - handles.len())?;
                    Some(if table { *defined } else { defined * PAGE })
                }
            }
        };
        for segment in &shape.elements {
            let (Some(start), Some(length)) = (
                offset(segment.offset),
                size(&shape.tables, &imported[1], segment.target, true),
            ) else {
                continue;
            };
            if start.saturating_add(segment.length) > length {
                return Some("table index is out of bounds".to_owned());
            }
        }
        for segment in &shape.data {
            let (Some(start), Some(length)) = (
                offset(segment.offset),
                size(&shape.memories, &imported[2], segment.target, false),
            ) else {
                continue;
            };
            if start.saturating_add(segment.length) > length {
                return Some(format!(
                    "data segment {} is out of bounds (offset {start}, length {}, memory size {length})",
                    segment.index, segment.length
                ));
            }
        }
        None
    }

    /// The handle of each of `instance`'s exports, in its module's order: an exported import is
    /// the handle it was given, and an entity the instance defines gets one the first time it is
    /// exported.
    fn place(&mut self, instance: Instance, module: u32, imported: &[Vec<u32>; 4]) -> Vec<u32> {
        let Some(compiled) = self.modules.get(at(module)) else {
            return Vec::new();
        };
        let exports: Vec<(Box<str>, Kind, u32, u32)> = compiled
            .shape
            .exports
            .iter()
            .map(|export| {
                let imports = compiled.shape.imports(export.kind);
                (export.name.clone(), export.kind, export.index, imports)
            })
            .collect();
        let mut defined: FxHashMap<(usize, u32), u32> = FxHashMap::default();
        let mut out = Vec::with_capacity(exports.len());
        for (name, kind, index, imports) in exports {
            let slot = match kind {
                Kind::Func => 0,
                Kind::Table => 1,
                Kind::Memory => 2,
                Kind::Global => 3,
                Kind::Tag => {
                    out.push(u32::MAX);
                    continue;
                }
            };
            if kind != Kind::Func && index < imports {
                let given = imported[slot].get(at(index)).copied();
                out.push(given.unwrap_or(u32::MAX));
                continue;
            }
            if let Some(handle) = defined.get(&(slot, index)) {
                out.push(*handle);
                continue;
            }
            let found = instance.get_export(self.store(), &name);
            let handle = match found {
                Some(Extern::Func(func)) => {
                    let handle = self.funcs.handle(func);
                    if index >= imports {
                        if let Some(name) = self.funcs.names.get_mut(at(handle)) {
                            name.get_or_insert(index);
                        }
                    }
                    handle
                }
                Some(Extern::Table(table)) => push(&mut self.tables, table),
                Some(Extern::Memory(memory)) => push(&mut self.memories, memory),
                Some(Extern::Global(global)) => push(&mut self.globals, global),
                None => u32::MAX,
            };
            defined.insert((slot, index), handle);
            out.push(handle);
        }
        out
    }
}

impl Wasm {
    /// Keeps the hidden globals of a new instance: its [`CAUSE`], and the [`grown`] global of each
    /// memory it grows that JavaScript can hold, imported or exported.
    fn mark(&mut self, instance: Instance, module: u32, imported: &[u32], exported: &[u32]) {
        let store = self.store();
        let Some(compiled) = self.modules.get(at(module)) else {
            return;
        };
        let shape = &compiled.shape;
        if shape.divides {
            self.causes.extend(instance.get_global(&store, CAUSE));
        }
        for memory in &shape.grows {
            let handle = if *memory < shape.imports(Kind::Memory) {
                imported.get(at(*memory)).copied()
            } else {
                shape
                    .exports
                    .iter()
                    .zip(exported)
                    .find(|(export, _)| export.kind == Kind::Memory && export.index == *memory)
                    .map(|(_, handle)| *handle)
            };
            let flag = instance.get_global(&store, &grown(*memory));
            if let (Some(handle), Some(flag)) = (handle, flag) {
                self.grown.entry(handle).or_default().push(flag);
            }
        }
    }

    /// V8's text for a trap wasmi answers one code for, told apart by the [`CAUSE`] the
    /// instruction that trapped set, which is cleared.
    fn cause(&self, code: TrapCode) -> &'static str {
        let mut store = self.store();
        let set = self.causes.iter().find_map(|global| {
            let cause = global.get(&store).i32().filter(|cause| *cause != 0)?;
            Some((*global, cause))
        });
        if let Some((global, _)) = set {
            if global.set(&mut store, Val::I32(0)).is_err() {
                return trap(code);
            }
        }
        match (code, set.map(|(_, cause)| cause)) {
            (TrapCode::IntegerDivisionByZero, Some(cause)) if cause == i32::from(REMAINDER) => {
                "remainder by zero"
            }
            (TrapCode::IntegerOverflow, Some(cause)) if cause == i32::from(DIVISION) => {
                "divide result unrepresentable"
            }
            _ => trap(code),
        }
    }
}

impl Drop for Wasm {
    fn drop(&mut self) {
        // SAFETY: the store was leaked from a box in `new` and nothing reaches it any more.
        drop(unsafe { Box::from_raw(self.store.as_ptr()) });
    }
}

fn wasm<'a>(call: &Call<'_>) -> &'a mut Wasm {
    Wasm::of(call.ctx)
}

fn at(handle: u32) -> usize {
    usize::try_from(handle).unwrap_or(usize::MAX)
}

fn push<T>(items: &mut Vec<T>, item: T) -> u32 {
    items.push(item);
    u32::try_from(items.len() - 1).unwrap_or(u32::MAX)
}

fn number(value: u32) -> JSValue {
    JSValue::number(f64::from(value))
}

/// A page count, a length or a limit as a number: each is at most 2^32, which converts exactly.
#[expect(
    clippy::cast_precision_loss,
    reason = "each count is at most 2^32, which converts exactly"
)]
fn count(value: u64) -> JSValue {
    JSValue::number(value as f64)
}

/// `validate(bytes)`: whether the bytes compile.
fn validate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let bytes = call.bytes(0)?;
    let valid = bytes.starts_with(b"\0asm\x01\0\0\0")
        && wasmi::Module::validate(&wasm.engine, bytes).is_ok();
    Ok(Call::boolean_value(valid))
}

/// `compile(bytes)`: the module's handle, or V8's text for why the bytes do not compile.
fn compile(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let bytes = call.bytes(0)?;
    match Compiled::new(&wasm.engine, bytes) {
        Ok(compiled) => Ok(number(push(&mut wasm.modules, compiled))),
        Err(reason) => Ok(call.string(&reason)),
    }
}

/// `imports(module)`: each import as `[module, name, kind, type]`, in the module's order, a
/// function's type its parameters and results, a global's its value type and mutability, a
/// memory's its limits, a table's its element type and limits.
fn imports(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let compiled = wasm.module(call, 0)?;
    let declared: Vec<_> = compiled.module.imports().collect();
    let mut out = Vec::with_capacity(declared.len());
    for (_, position) in &compiled.shape.imports {
        let import = declared.get(*position).ok_or_else(missing)?;
        let (kind, ty) = match import.ty() {
            ExternType::Func(ty) => (Kind::Func, signature_of(call, ty)),
            ExternType::Global(ty) => (Kind::Global, global_type(call, *ty)),
            ExternType::Memory(ty) => (
                Kind::Memory,
                call.array(&[count(ty.minimum()), limit(ty.maximum())]),
            ),
            ExternType::Table(ty) => (
                Kind::Table,
                call.array(&[
                    call.string(element_name(ty.element())),
                    count(ty.minimum()),
                    limit(ty.maximum()),
                ]),
            ),
        };
        out.push(call.array(&[
            call.string(import.module()),
            call.string(import.name()),
            call.string(kind.name()),
            ty,
        ]));
    }
    Ok(call.array(&out))
}

/// `exports(module)`: each export as `[name, kind]`, in the module's order.
fn exports(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let compiled = wasm.module(call, 0)?;
    let out: Vec<JSValue> = compiled
        .shape
        .exports
        .iter()
        .map(|export| call.array(&[call.string(&export.name), call.string(export.kind.name())]))
        .collect();
    Ok(call.array(&out))
}

/// `sections(module, name)`: a copy of each custom section named `name`, in order.
fn sections(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let compiled = wasm.module(call, 0)?;
    let name = call.text(1)?;
    let out: Vec<JSValue> = compiled
        .module
        .custom_sections()
        .filter(|section| section.name() == name.str())
        .map(|section| call.buffer(section.data()))
        .collect();
    Ok(call.array(&out))
}

/// `instantiate(module, imports, dispatch)`: the instance's handle, or `[kind, message, import]`
/// for why it could not be made: a `"link"` failure names the import, a `"segment"` one an
/// active segment out of bounds, and a `"runtime"` one a trap of the start function.
fn instantiate(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let module = index(call, 0)?;
    let compiled = wasm.modules.get(at(module)).ok_or_else(missing)?;
    let declared: Vec<_> = compiled.module.imports().collect();
    let list = call.arg(1);
    let mut externs: Vec<Option<Extern>> = vec![None; declared.len()];
    let mut handles: [Vec<u32>; 4] = Default::default();
    let mut refusals = Vec::new();
    for (position, (_, slot)) in compiled.shape.imports.iter().enumerate() {
        let import = declared.get(*slot).ok_or_else(missing)?;
        let item = element(ctx, list, u32::try_from(position).unwrap_or(u32::MAX));
        let handle = value::handle(ctx, item);
        // SAFETY: `item` is the reference `element` answered.
        unsafe { sys::JS_FreeValue(ctx, item) };
        let handle = handle?;
        let store = wasm.store();
        let (made, refused) = match import.ty() {
            ExternType::Func(ty) => {
                let func = wasm.funcs.get(handle).ok_or_else(missing)?;
                handles[0].push(handle);
                let refused = (func.ty(&store) != *ty)
                    .then(|| "imported function does not match the expected type".to_owned());
                (Extern::Func(func), refused)
            }
            ExternType::Table(ty) => {
                let table = *wasm.tables.get(at(handle)).ok_or_else(missing)?;
                handles[1].push(handle);
                let refused = table_mismatch(&table.ty(&store), table.size(&store), ty, position);
                (Extern::Table(table), refused)
            }
            ExternType::Memory(ty) => {
                let memory = *wasm.memories.get(at(handle)).ok_or_else(missing)?;
                handles[2].push(handle);
                let refused = memory_mismatch(&memory.ty(&store), memory.size(&store), ty);
                (Extern::Memory(memory), refused)
            }
            ExternType::Global(ty) => {
                let global = *wasm.globals.get(at(handle)).ok_or_else(missing)?;
                handles[3].push(handle);
                let actual = global.ty(&store);
                let refused = if actual.mutability() != ty.mutability() {
                    Some("imported global does not match the expected mutability".to_owned())
                } else if actual.content() != ty.content() {
                    Some("imported global does not match the expected type".to_owned())
                } else {
                    None
                };
                (Extern::Global(global), refused)
            }
        };
        if let Some(reason) = refused {
            refusals.push((matches!(made, Extern::Memory(_)), position, reason));
        }
        if let Some(entry) = externs.get_mut(*slot) {
            *entry = Some(made);
        }
    }
    // V8 checks every memory before any other import (`InstanceBuilder::ProcessImportedMemories`).
    let refused = refusals
        .iter()
        .find(|(memory, _, _)| *memory)
        .or_else(|| refusals.first());
    if let Some((_, position, reason)) = refused {
        return Ok(failed(call, "link", reason, *position));
    }
    let externs: Vec<Extern> = externs
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(missing)?;
    if let Some(reason) = wasm.segments(compiled, &handles) {
        return Ok(call.array(&[call.string("segment"), call.string(&reason)]));
    }
    let compiled = compiled.module.clone();
    let entered = wasm.enter(ctx, call.arg(2));
    let made = Instance::new(wasm.store(), &compiled, &externs);
    wasm.leave(ctx, &entered);
    let instance = match made {
        Ok(instance) => instance,
        Err(error) => {
            let message = failure(call, &error)?;
            let made = call.array(&[call.string("runtime"), message]);
            return Ok(made);
        }
    };
    let exported = wasm.place(instance, module, &handles);
    wasm.mark(instance, module, &handles[2], &exported);
    Ok(number(push(
        &mut wasm.instances,
        Placed {
            instance,
            module,
            exports: exported,
        },
    )))
}

/// `[kind, message, import]` for an instance that could not be made.
fn failed(call: &Call<'_>, kind: &str, reason: &str, import: usize) -> JSValue {
    call.array(&[
        call.string(kind),
        call.string(reason),
        number(u32::try_from(import).unwrap_or(u32::MAX)),
    ])
}

/// V8's text for a table import that does not match the module's declaration
/// (`InstanceBuilder::ProcessImportedTable`).
fn table_mismatch(
    actual: &TableType,
    size: u64,
    declared: &TableType,
    import: usize,
) -> Option<String> {
    if size < declared.minimum() {
        return Some(format!(
            "table import {import} is smaller than initial {}, got {size}",
            declared.minimum()
        ));
    }
    if let Some(maximum) = declared.maximum() {
        let Some(actual_maximum) = actual.maximum() else {
            return Some(format!(
                "table import {import} has no maximum length, expected {maximum}"
            ));
        };
        if actual_maximum > maximum {
            return Some(format!(
                "table import {import} has a larger maximum size {actual_maximum:x} than the module's declared maximum {maximum}"
            ));
        }
    }
    if actual.element() != declared.element() {
        return Some("imported table does not match the expected type".to_owned());
    }
    None
}

/// V8's text for a memory import that does not match the module's declaration
/// (`InstanceBuilder::ProcessImportedMemories`).
fn memory_mismatch(actual: &MemoryType, pages: u64, declared: &MemoryType) -> Option<String> {
    if pages < declared.minimum() {
        return Some(format!(
            "memory import has {pages} pages which is smaller than the declared initial of {}",
            declared.minimum()
        ));
    }
    if let Some(maximum) = declared.maximum() {
        let Some(actual_maximum) = actual.maximum() else {
            return Some(format!(
                "memory import has no maximum limit, expected at most {}",
                u32::MAX
            ));
        };
        if actual_maximum > maximum {
            return Some(format!(
                "memory import has a larger maximum size {actual_maximum} than the module's declared maximum {maximum}"
            ));
        }
    }
    None
}

/// `exported(instance)`: each export as `[name, kind, handle]`, in its module's order.
fn exported(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let placed = wasm
        .instances
        .get(at(index(call, 0)?))
        .ok_or_else(missing)?;
    let compiled = wasm.modules.get(at(placed.module)).ok_or_else(missing)?;
    let items: Vec<JSValue> = compiled
        .shape
        .exports
        .iter()
        .zip(&placed.exports)
        .map(|(export, handle)| {
            call.array(&[
                call.string(&export.name),
                call.string(export.kind.name()),
                number(*handle),
            ])
        })
        .collect();
    Ok(call.array(&items))
}

/// `host(params, results, index)`: a function calling the shim's function at `index`.
fn host(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let params = types(ctx, call.arg(0))?;
    let results = types(ctx, call.arg(1))?;
    let shim = index(call, 2)?;
    let ty = FuncType::new(params, results.iter().copied());
    let results: Box<[ValType]> = results.into_boxed_slice();
    let func = Func::new(wasm.context(), ty, move |caller, params, out| {
        host::call(caller, shim, &results, params, out)
    });
    Ok(number(wasm.func(func)))
}

/// `signature(func)`: its parameters' and results' value types.
fn signature(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let (_, func) = value::func(wasm, call, 0)?;
    let ty = func.ty(wasm.store());
    Ok(signature_of(call, &ty))
}

fn signature_of(call: &Call<'_>, ty: &FuncType) -> JSValue {
    call.array(&[names(call, ty.params()), names(call, ty.results())])
}

fn global_type(call: &Call<'_>, ty: wasmi::GlobalType) -> JSValue {
    call.array(&[
        call.string(value::name(ty.content()).to_str().unwrap_or_default()),
        Call::boolean_value(ty.mutability().is_mut()),
    ])
}

/// `name(func)`: its index in the module that defines it, or `null` for a function no
/// module has.
fn name(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let (handle, func) = value::func(wasm, call, 0)?;
    Ok(wasm.name(handle, func).map_or(JSValue::NULL, number))
}

/// `call(func, args, dispatch)`: its results, or the text of the trap that ended it.
fn call(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let (_, func) = value::func(wasm, call, 0)?;
    let ty = func.ty(wasm.store());
    let list = call.arg(1);
    let mut inputs = Vec::with_capacity(ty.params().len());
    for (position, param) in ty.params().iter().enumerate() {
        let item = element(ctx, list, u32::try_from(position).unwrap_or(u32::MAX));
        let read = wasm.read(ctx, item, *param);
        // SAFETY: `item` is the reference `element` answered.
        unsafe { sys::JS_FreeValue(ctx, item) };
        inputs.push(read?);
    }
    let mut outputs: Vec<Val> = ty
        .results()
        .iter()
        .map(|ty| Val::default_for_ty(*ty))
        .collect();
    let entered = wasm.enter(ctx, call.arg(2));
    let ran = func.call(wasm.store(), &inputs, &mut outputs);
    wasm.leave(ctx, &entered);
    if let Err(error) = ran {
        return failure(call, &error);
    }
    let mut items = Vec::with_capacity(outputs.len());
    for output in &outputs {
        match wasm.write(ctx, output) {
            Ok(item) => items.push(item),
            Err(fault) => {
                for item in items {
                    // SAFETY: each item is a reference made above, freed once.
                    unsafe { sys::JS_FreeValue(ctx, item) };
                }
                return Err(fault);
            }
        }
    }
    Ok(call.array(&items))
}

/// What a call into WebAssembly that failed answers: the text of a trap, which the shim throws
/// as a `RuntimeError`; or the exception JavaScript threw inside it, pending; or the end of the
/// run, out of fuel.
fn failure(call: &Call<'_>, error: &wasmi::Error) -> Result<JSValue, Fault> {
    if error.downcast_ref::<Thrown>().is_some() {
        return Err(Fault::Pending);
    }
    match error.as_trap_code() {
        Some(TrapCode::OutOfFuel) => Err(exceeded(call.ctx)),
        Some(TrapCode::StackOverflow) => Err(Fault::range("Maximum call stack size exceeded")),
        Some(code @ (TrapCode::IntegerDivisionByZero | TrapCode::IntegerOverflow)) => {
            Ok(call.string(Wasm::of(call.ctx).cause(code)))
        }
        Some(code) => Ok(call.string(trap(code))),
        None => Ok(call.string(&error.to_string())),
    }
}

/// V8's text for each trap (`MessageTemplate::kWasmTrap*`); [`Wasm::cause`] tells apart the
/// remainder and the signed division wasmi answers these codes for.
const fn trap(code: TrapCode) -> &'static str {
    match code {
        TrapCode::UnreachableCodeReached => "unreachable",
        TrapCode::MemoryOutOfBounds => "memory access out of bounds",
        TrapCode::TableOutOfBounds => "table index is out of bounds",
        TrapCode::IndirectCallToNull => "null function",
        TrapCode::BadSignature => "function signature mismatch",
        TrapCode::IntegerDivisionByZero => "divide by zero",
        TrapCode::IntegerOverflow | TrapCode::BadConversionToInteger => {
            "float unrepresentable in integer range"
        }
        TrapCode::StackOverflow => "Maximum call stack size exceeded",
        TrapCode::OutOfFuel => "Function execution timed out",
        TrapCode::GrowthOperationLimited | TrapCode::OutOfSystemMemory => "Out of memory",
    }
}

/// Ends the run past its budget, as the engine's interrupt does: the error is QuickJS's own,
/// which no `catch` in the run can hold.
#[cold]
#[inline(never)]
fn exceeded(ctx: *mut JSContext) -> Fault {
    state(ctx).segment.exceeded = true;
    // SAFETY: the context is live; the exception thrown is taken, marked uncatchable and
    // thrown again.
    unsafe {
        sys::JS_ThrowInternalError(ctx, c"%s".as_ptr(), c"interrupted".as_ptr());
        let error = sys::JS_GetException(ctx);
        sys::JS_SetUncatchableError(ctx, error);
        sys::JS_Throw(ctx, error);
    }
    Fault::Pending
}

/// `memory(minimum, maximum)`: a new memory, its maximum `-1` for none.
fn memory(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let minimum = whole(call.number(0)?);
    let maximum = call.number(1)?;
    let maximum = (maximum >= 0.0).then(|| whole(maximum));
    let made = Memory::new(wasm.context(), MemoryType::new(minimum, maximum))
        .map_err(|_| Fault::range("WebAssembly.Memory(): could not allocate memory"))?;
    Ok(number(push(&mut wasm.memories, made)))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the shim passes counts it checked against V8's bounds"
)]
fn whole(value: f64) -> u32 {
    value.clamp(0.0, f64::from(u32::MAX)) as u32
}

/// `buffer(memory)`: its `ArrayBuffer`.
fn buffer(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let (handle, _) = wasm.memory(call, 0)?;
    wasm.buffer(call.ctx, handle)
}

/// `grow(memory, delta)`: its size in pages before, `-2` when that passes its maximum, or `-1`
/// when it cannot grow so far; its buffer is detached either way, as the JS API's `grow`
/// refreshes it.
fn grow(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let (handle, memory) = wasm.memory(call, 0)?;
    let delta = u64::from(whole(call.number(1)?));
    let mut store = wasm.store();
    let current = memory.size(&store);
    let maximum = memory.ty(&store).maximum();
    let grown = if maximum.is_some_and(|maximum| current.saturating_add(delta) > maximum) {
        JSValue::number(-2.0)
    } else if current.saturating_add(delta) > MAX_PAGES {
        JSValue::number(-1.0)
    } else {
        memory
            .grow(&mut store, delta)
            .map_or_else(|_| JSValue::number(-1.0), count)
    };
    wasm.release(call.ctx, handle);
    Ok(grown)
}

/// `pages(memory)`: its size in pages.
fn pages(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let (_, memory) = wasm.memory(call, 0)?;
    Ok(count(memory.size(wasm.store())))
}

fn limit(value: Option<u64>) -> JSValue {
    value.map_or(JSValue::NULL, count)
}

fn element_name(ty: wasmi::RefType) -> &'static str {
    match ty {
        wasmi::RefType::Func => "anyfunc",
        wasmi::RefType::Extern => "externref",
    }
}

/// `table(element, minimum, maximum, value)`: a new table of `value`, its maximum `-1` for none.
fn table(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let element = Text::of(ctx, call.arg(0));
    let element = match value::decode(element.str()) {
        Some(ValType::FuncRef) => wasmi::RefType::Func,
        Some(ValType::ExternRef) => wasmi::RefType::Extern,
        _ => return Err(missing()),
    };
    let minimum = whole(call.number(1)?);
    let maximum = call.number(2)?;
    let maximum = (maximum >= 0.0).then(|| whole(maximum));
    let init = wasm.referent(ctx, call.arg(3), element)?;
    let made = Table::new(
        wasm.context(),
        TableType::new(element, minimum, maximum),
        init,
    )
    .map_err(|_| Fault::range("WebAssembly.Table(): could not allocate the table"))?;
    Ok(number(push(&mut wasm.tables, made)))
}

/// `element(table)`: its element type, `"anyfunc"` or `"externref"`.
fn element_type(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let table = wasm.table(call, 0)?;
    Ok(call.string(element_name(table.ty(wasm.store()).element())))
}

/// `length(table)`.
fn table_length(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let table = wasm.table(call, 0)?;
    Ok(count(table.size(wasm.store())))
}

/// `get(table, index)`: the element, which the shim checked is in bounds.
fn table_get(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let table = wasm.table(call, 0)?;
    let slot = u64::from(index(call, 1)?);
    let found = table.get(wasm.store(), slot);
    wasm.reference(ctx, found)
}

/// `set(table, index, value)`.
fn table_set(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let table = wasm.table(call, 0)?;
    let slot = u64::from(index(call, 1)?);
    let ty = table.ty(wasm.store()).element();
    let value = wasm.referent(ctx, call.arg(2), ty)?;
    table
        .set(wasm.store(), slot, value)
        .map_err(|_| Fault::range("table index is out of bounds"))?;
    Ok(JSValue::UNDEFINED)
}

/// `extend(table, delta, value)`: its length before, or `-1` when it cannot grow so far.
fn table_grow(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let table = wasm.table(call, 0)?;
    let delta = u64::from(index(call, 1)?);
    let ty = table.ty(wasm.store()).element();
    let value = wasm.referent(ctx, call.arg(2), ty)?;
    let grown = table.grow(wasm.store(), delta, value);
    Ok(grown.map_or_else(|_| JSValue::number(-1.0), count))
}

/// `global(type, mutable, value)`: a new global.
fn global(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let ty = Text::of(ctx, call.arg(0));
    let ty = value::decode(ty.str()).ok_or_else(missing)?;
    let mutability = if call.boolean(1) {
        Mutability::Var
    } else {
        Mutability::Const
    };
    let value = wasm.read(ctx, call.arg(2), ty)?;
    let made = Global::new(wasm.context(), value, mutability);
    Ok(number(push(&mut wasm.globals, made)))
}

/// `kind(global)`: `[type, mutable]`.
fn global_kind(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    let global = wasm.global(call, 0)?;
    Ok(global_type(call, global.ty(wasm.store())))
}

/// `read(global)`: its value.
fn global_read(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let global = wasm.global(call, 0)?;
    let value = global.get(wasm.store());
    wasm.write(ctx, &value)
}

/// `write(global, value)`: sets a mutable global, which the shim checked it is.
fn global_write(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let ctx = call.ctx;
    let wasm = wasm(call);
    let global = wasm.global(call, 0)?;
    let ty = global.ty(wasm.store()).content();
    let value = wasm.read(ctx, call.arg(1), ty)?;
    global
        .set(wasm.store(), value)
        .map_err(|_| Fault::kind("Can't set the value of an immutable global."))?;
    Ok(JSValue::UNDEFINED)
}

/// `holds(buffer)`: whether `buffer` is a memory's.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a native has the table's signature, which answers a fault"
)]
fn holds(call: &mut Call<'_>) -> Result<JSValue, Fault> {
    let wasm = wasm(call);
    Ok(Call::boolean_value(wasm.holds(call.arg(0))))
}
