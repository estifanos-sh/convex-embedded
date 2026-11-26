mod performer;

use std::{
    ffi::{CStr, c_char, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

use binding::rows::{Mark, Rows, Sink};
use binding::values::Values;
use pack::Renamed;

pub use performer::CemPerformer;

use super::{BridgeError, dial, json_read, json_write, open};
use crate::{Answer, Host, Settled as Settle};

/// Owned byte buffer returned across the C ABI.
#[repr(C)]
pub struct CemBuffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub capacity: usize,
}

impl CemBuffer {
    pub(crate) fn from_vec(bytes: Vec<u8>) -> Self {
        let mut bytes = std::mem::ManuallyDrop::new(bytes);
        Self {
            ptr: bytes.as_mut_ptr(),
            len: bytes.len(),
            capacity: bytes.capacity(),
        }
    }

    const fn empty() -> Self {
        Self {
            ptr: ptr::null_mut(),
            len: 0,
            capacity: 0,
        }
    }
}

/// Admits this library for a platform whose generated contracts are the NUL-terminated `bridge`,
/// `wire` and `storage`, answering whether it was built from the same package; a library that was
/// not answers `false` and writes its `EMBEDDED_RUNTIME` failure into a non-null `error`.
///
/// # Safety
///
/// Each must be a valid NUL-terminated C string for this synchronous call. A non-null `error`
/// must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_admit(
    bridge: *const c_char,
    wire: *const c_char,
    storage: *const c_char,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: the caller's contract above.
        let (bridge, wire, storage) = unsafe {
            (
                required_string(bridge, "bridge")?,
                required_string(wire, "wire")?,
                required_string(storage, "storage")?,
            )
        };
        Ok(super::admit(&bridge, &wire, &storage)?)
    })
    .is_some()
}

/// Where a posted call's reply goes: `settle(context, reply)`, called once by the core's thread,
/// or by the caller when the input cannot be queued. The reply is the host's to free with
/// `cem_buffer_free`.
pub type CemSettle = extern "C" fn(*mut c_void, CemBuffer);

/// The host's context for one posted call, handed back to its `settle` on whichever thread
/// answers.
struct Settled {
    context: *mut c_void,
    settle: CemSettle,
}

// SAFETY: `cem_call`'s contract requires `context` to be usable by `settle` on any thread.
unsafe impl Send for Settled {}

impl Settled {
    fn send(self, reply: Vec<u8>) {
        (self.settle)(self.context, CemBuffer::from_vec(reply));
    }
}

impl Settled {
    fn finish(self, result: Result<(), binding::Failure>) {
        let reply = match result {
            Ok(()) => CemBuffer::empty(),
            Err(failure) => CemBuffer::from_vec(failure.bridge().into_bytes()),
        };
        (self.settle)(self.context, reply);
    }

    fn once(self) -> Settle<()> {
        Settle::new(Box::new(move |result| self.finish(result)), closed)
    }
}

/// Where an open's outcome goes: `settle(context, handle, error)`, called once from the core's own
/// thread, or by the caller when the input is refused. `handle` is `0` and `error` holds a UTF-8
/// error on failure; otherwise `error` is empty. The error is the host's to free with
/// `cem_buffer_free`.
pub type CemOpened = extern "C" fn(*mut c_void, u64, CemBuffer);

struct Opened {
    context: *mut c_void,
    settle: CemOpened,
}

// SAFETY: `cem_open_path`'s contract requires `context` to be usable by `settle` on any thread.
unsafe impl Send for Opened {}

impl Opened {
    fn finish(self, result: Result<u64, binding::Failure>) {
        match result {
            Ok(handle) => (self.settle)(self.context, handle, CemBuffer::empty()),
            Err(failure) => {
                (self.settle)(
                    self.context,
                    0,
                    CemBuffer::from_vec(failure.bridge().into_bytes()),
                );
            }
        }
    }

    fn once(self) -> Settle<u64> {
        Settle::new(Box::new(move |result| self.finish(result)), closed)
    }
}

/// Opens a store without waiting: the core's own thread opens it and answers through
/// `settle(context, handle, error)` exactly once. The store's effects go to `performer`, copied
/// before this returns, whose `release` is called once the store has closed or failed to open.
///
/// # Safety
///
/// `path` must be a valid NUL-terminated C string. Each non-null optional string must also be a
/// valid NUL-terminated C string. `key` points to the store's 32-byte key, read from the platform's
/// secret slot, which the caller wipes once this returns. They are copied before this returns.
/// `performer` points to a
/// filled `CemPerformer` whose functions accept its `context` on any thread. `settle` must accept
/// `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_open_path(
    path: *const c_char,
    selector_key: *const c_char,
    default_identity_key: *const c_char,
    key: *const u8,
    performer: *const CemPerformer,
    context: *mut c_void,
    settle: CemOpened,
) {
    let opened = Opened { context, settle }.once();
    if key.is_null() {
        return opened.send(Err(BridgeError::Protocol(
            "the store's key is null".to_owned(),
        )
        .failure()));
    }
    // SAFETY: the caller's contract above: `key` points to 32 readable bytes for this call.
    let key = unsafe { key.cast::<[u8; 32]>().read_unaligned() };
    // SAFETY: the caller's contract above; the table is copied out once and owned from here.
    let performer = unsafe { performer.as_ref() }.map(|table| {
        // SAFETY: as above: `table` is a valid `CemPerformer`, read once.
        let table: Box<dyn crate::Performer> =
            Box::new(unsafe { std::ptr::from_ref(table).read() });
        table
    });
    let Some(performer) = performer else {
        return opened.send(Err(BridgeError::Protocol(
            "the performer is null".to_owned(),
        )
        .failure()));
    };
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        let parsed = (|| {
            // SAFETY: this exported function's contract requires each non-null input to be a
            // valid, NUL-terminated C string for the duration of this call.
            let path = unsafe { required_string(path, "path")? };
            // SAFETY: same foreign-caller contract as above; null represents `None`.
            let selector_key = unsafe { optional_string(selector_key)? };
            // SAFETY: same foreign-caller contract as above; null represents `None`.
            let default_identity_key = unsafe { optional_string(default_identity_key)? };
            Ok::<_, BridgeError>((path, selector_key, default_identity_key))
        })();
        match parsed {
            Ok((path, selector_key, default_identity_key)) => {
                open(
                    path,
                    selector_key,
                    default_identity_key,
                    key,
                    performer,
                    opened,
                );
            }
            Err(error) => opened.send(Err(error.failure())),
        }
    }))
    .ok();
}

/// Deletes the store at `path` without waiting, refused while any store holds it open. A thread
/// the library owns answers through `settle(context, error)` exactly once; `error` is empty on
/// success and holds a UTF-8 error otherwise.
///
/// # Safety
///
/// `path` must be a valid NUL-terminated C string, copied before this returns. `settle` must
/// accept `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_delete_path(
    path: *const c_char,
    context: *mut c_void,
    settle: CemSettle,
) {
    let deleted = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        // SAFETY: this exported function's contract requires `path` to be a valid,
        // NUL-terminated C string for the duration of this call.
        match unsafe { required_string(path, "path") } {
            Ok(path) => crate::delete(path, deleted),
            Err(error) => deleted.send(Err(error.failure())),
        }
    }))
    .ok();
}

/// A file of a pack the build put in `cem_place`'s `origin` under a name of its own: `name` in the
/// packer's output (`manifest`, `<digest>.sec`), `from` where the build put it.
#[repr(C)]
pub struct CemFile {
    pub name: *const c_char,
    pub from: *const c_char,
}

/// What a placing answers beside its root, `<dir>/manifest`: the hashes of the application's
/// module graph and schema the manifest records, and its store's schema as the core's binding
/// encodes it, which the store's `setup` takes. Each is borrowed for the call alone.
#[repr(C)]
pub struct CemPlacement {
    pub graph: CemSlice,
    pub schema: CemSlice,
    pub store: CemSlice,
}

/// Where a placing's outcome goes: `settle(context, placement, error)`, called once from a thread
/// the library owns. On success `placement` points to the placing and `error` is empty; on failure
/// `placement` is null and `error` holds a UTF-8 error, the host's to free with `cem_buffer_free`.
pub type CemPlaced = extern "C" fn(*mut c_void, *const CemPlacement, CemBuffer);

struct Placing {
    context: *mut c_void,
    settle: CemPlaced,
}

// SAFETY: `cem_place`'s contract requires `context` to be usable by `settle` on any thread.
unsafe impl Send for Placing {}

impl Placing {
    fn finish(self, result: Result<crate::Placed, binding::Failure>) {
        match result {
            Ok(placed) => {
                let placement = CemPlacement {
                    graph: CemSlice::of(placed.graph.as_bytes()),
                    schema: CemSlice::of(placed.schema.as_bytes()),
                    store: CemSlice::of(&placed.store),
                };
                (self.settle)(self.context, &raw const placement, CemBuffer::empty());
            }
            Err(failure) => (self.settle)(
                self.context,
                ptr::null(),
                CemBuffer::from_vec(failure.bridge().into_bytes()),
            ),
        }
    }

    fn once(self) -> Settle<crate::Placed> {
        Settle::new(Box::new(move |result| self.finish(result)), closed)
    }
}

/// Places an application's pack in the directory `dir` without waiting, each section verified as
/// it is copied, once: the build put its files in `origin`, those `files` renames (`count` of them)
/// under names of their own and every other under its name in the packer's output, a directory, or on Android with a non-null `assets`, an `AAssetManager *`, a
/// directory of the package's assets (the root when empty). A thread the library owns answers through
/// `settle(context, placement, error)` exactly once (`CemPlaced`); on success `<dir>/manifest` is
/// the root to install.
///
/// # Safety
///
/// `dir` and `origin` must be valid NUL-terminated C strings, and `files` must point to `count`
/// files whose `name` and `from` are such strings; all are copied before this returns. `assets` is null, or on Android an asset manager valid until `settle` is called.
/// `settle` must accept `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_place(
    dir: *const c_char,
    files: *const CemFile,
    count: usize,
    origin: *const c_char,
    assets: *mut c_void,
    context: *mut c_void,
    settle: CemPlaced,
) {
    let placed = Placing { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        let parsed = (|| {
            // SAFETY: this exported function's contract requires each to be a valid,
            // NUL-terminated C string for the duration of this call.
            let (dir, origin) = unsafe {
                (
                    required_string(dir, "dir")?,
                    required_string(origin, "origin")?,
                )
            };
            let mut renamed = Vec::with_capacity(count);
            // SAFETY: the caller's contract above: `files` holds `count` files.
            for file in unsafe { listed(files, count)? } {
                // SAFETY: as above, for each file's names.
                let (name, from) = unsafe {
                    (
                        required_string(file.name, "file name")?,
                        required_string(file.from, "file origin")?,
                    )
                };
                renamed.push((name, from));
            }
            // SAFETY: the caller's contract above for `assets`.
            let rest = unsafe { built(origin, assets) };
            Ok::<_, BridgeError>((
                dir,
                Renamed {
                    files: renamed,
                    rest,
                },
            ))
        })();
        match parsed {
            Ok((dir, origin)) => crate::place(Box::new(origin), dir, placed),
            Err(error) => placed.send(Err(error.failure())),
        }
    }))
    .ok();
}

/// Reads the application's pack whose manifest is `root` where the build put it, its sections
/// mapped there and nothing copied, without waiting: a thread the library owns answers through
/// `settle(context, placement, error)` exactly once (`CemPlaced`), and `root` is the root to
/// install.
///
/// # Safety
///
/// `root` must be a valid NUL-terminated C string, copied before this returns. `settle` must
/// accept `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_map(root: *const c_char, context: *mut c_void, settle: CemPlaced) {
    let placed = Placing { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        // SAFETY: this exported function's contract requires a valid, NUL-terminated C string
        // for the duration of this call.
        match unsafe { required_string(root, "root") } {
            Ok(root) => crate::map(root, placed),
            Err(error) => placed.send(Err(error.failure())),
        }
    }))
    .ok();
}

/// # Safety
///
/// `files` points to `count` initialized files for the duration of the call, or `count` is zero.
unsafe fn listed<'a>(files: *const CemFile, count: usize) -> Result<&'a [CemFile], BridgeError> {
    if count == 0 {
        return Ok(&[]);
    }
    if files.is_null() {
        return Err(BridgeError::Protocol(
            "files are null with a non-zero count".to_owned(),
        ));
    }
    // SAFETY: the caller's contract above.
    Ok(unsafe { std::slice::from_raw_parts(files, count) })
}

/// Where the build put the files the caller does not carry.
///
/// # Safety
///
/// `assets` is null, or on Android an asset manager valid until the placing ends.
unsafe fn built(origin: String, assets: *mut c_void) -> Box<dyn pack::Origin + Send> {
    cfg_select! {
        all(target_os = "android", feature = "abi-jni") => {
            if !assets.is_null() {
                // SAFETY: the caller's contract above.
                return Box::new(unsafe { super::jni::Assets::new(assets.cast(), origin) });
            }
        }
        _ => {
            let _ = assets;
        }
    }
    Box::new(pack::Directory::new(origin))
}

/// Closes the store without waiting: the core thread's last act answers through
/// `settle(context, error)` exactly once, after the store has released its files; `error` is empty
/// on success and holds a UTF-8 error otherwise.
///
/// # Safety
///
/// `settle` must accept `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_close(handle: u64, context: *mut c_void, settle: CemSettle) {
    let stopped = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || Host::find(handle).close(stopped))).ok();
}

/// Lets the store's lease go at the process's suspension without waiting, once the inputs given
/// before it have run; the core's thread holds every later event until `cem_resume` or
/// `cem_close` and answers through `settle(context, error)` exactly once, `error` empty on success
/// (docs/spec/storage/owner.yaml, Suspended).
///
/// # Safety
///
/// `settle` must accept `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_suspend(handle: u64, context: *mut c_void, settle: CemSettle) {
    let settled = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        Host::find(handle).suspend(settled);
    }))
    .ok();
}

/// Takes the store's lease again without waiting on it here: the core's thread waits for any
/// other holder, serves the events it held, and answers through `settle(context, error)` exactly
/// once, `error` empty on success.
///
/// # Safety
///
/// `settle` must accept `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_resume(handle: u64, context: *mut c_void, settle: CemSettle) {
    let resumed = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || Host::find(handle).resume(resumed))).ok();
}

/// Dispatches one encoded call without waiting on its reply. The core owns its run and answers
/// through `settle(context, reply)` exactly once; a call that cannot be queued answers here.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call; the input queue keeps its own copy. `settle` must accept
/// `context` on any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_call(
    handle: u64,
    bytes: *const u8,
    len: usize,
    context: *mut c_void,
    settle: CemSettle,
) {
    // SAFETY: this exported function's contract requires `bytes` to describe `len` initialized
    // bytes for this synchronous call, and the input queue copies them.
    let request = unsafe { borrowed(bytes, len) };
    // `context` passes from the host to the library here and nowhere else: `answer` hands it back
    // through `settle` exactly once, sent or dropped unsent (a panic, a store closed under the
    // call).
    let settled = Settled { context, settle };
    let answer = Answer::new(Box::new(move |reply| settled.send(reply.join())));
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the settle unsent, which answers the caller closed; nothing else \
            crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || match request {
        Ok(bytes) => Host::find(handle).call(bytes, answer),
        Err(error) => answer.send(binding::Reply::failed(&error.failure())),
    }))
    .ok();
}

/// Queues the inputs `bytes` encodes, each a `CoreInput` in turn, for the core's next turn. A call
/// or watch they open under the number 0 is numbered by the store, and the number the last of them
/// was given is answered; 0 when none was.
///
/// On failure this answers 0 and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call. A non-null `error` must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_give(
    handle: u64,
    bytes: *const u8,
    len: usize,
    error: *mut CemBuffer,
) -> u32 {
    ffi_result(error, || {
        // SAFETY: the caller's contract above.
        Ok(Host::find(handle).give_encoded(unsafe { borrowed(bytes, len) }?)?)
    })
    .unwrap_or(0)
}

/// Hands the replication client the device's reachability. A store already closed ignores it, as
/// a platform's reachability callback may outlive it by one call.
#[unsafe(no_mangle)]
pub extern "C" fn cem_network(handle: u64, online: bool) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a closed store ignores reachability, and a panic is the store's own to report"
    )]
    catch_unwind(AssertUnwindSafe(|| {
        Host::find(handle)
            .give(vec![binding::CoreInput::Network { online }])
            .ok()
    }))
    .ok();
}

/// Hands the replication driver one UTF-8 frame of `socket`, waiting until it took it on its
/// credit, and answers whether it still reads frames; when it does not, the core's reason, which
/// the platform closes the socket with, is written into a non-null `reason`, the platform's to free
/// with `cem_buffer_free`. Only the socket's own receive thread calls it, never the core's owning
/// thread.
///
/// On failure this returns `false` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call; they are copied into the core's input queue. A non-null `reason` and a
/// non-null `error` must each point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_frame(
    handle: u64,
    socket: u32,
    bytes: *const u8,
    len: usize,
    reason: *mut CemBuffer,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: this exported function's contract requires `bytes` to describe `len`
        // initialized bytes for this synchronous call.
        let message = String::from_utf8(unsafe { owned_bytes(bytes, len) }?)
            .map_err(|_| BridgeError::Protocol("a frame is not UTF-8".to_owned()))?;
        let unread = Host::find(handle).frame(socket, message)?;
        write_error(
            reason,
            unread.map_or_else(CemBuffer::empty, |unread| {
                CemBuffer::from_vec(unread.as_bytes().to_vec())
            }),
        );
        Ok(unread.is_none())
    })
    .unwrap_or(false)
}

/// Writes the `size` bytes the transfer `op` reads to `path`, answering whether the store held them
/// all.
///
/// On failure this returns `false` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// `path` must be a valid NUL-terminated C string. A non-null `error` must point to writable
/// `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_export_file(
    handle: u64,
    op: u32,
    size: u64,
    path: *const c_char,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: this exported function's contract requires `path` to be a valid,
        // NUL-terminated C string for the duration of this synchronous call.
        let path = unsafe { required_string(path, "path")? };
        Ok(Host::find(handle).export(op, size, &path)?)
    })
    .unwrap_or(false)
}

/// The `index`th chunk of what the POST `op` sends, for an upload the module streams:
/// its bytes start `*start` bytes into the buffer, where the store read them in place.
///
/// Past the last chunk, once `op` is no longer outstanding, or on failure, this returns an empty
/// buffer whose `ptr` is null; on failure it also writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// `start` must point to writable `uintptr_t` storage. A non-null `error` must point to writable
/// `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_transfer_chunk(
    handle: u64,
    op: u32,
    index: u32,
    start: *mut usize,
    error: *mut CemBuffer,
) -> CemBuffer {
    let chunk = ffi_result(error, || {
        let mut out = Vec::new();
        Ok(Host::find(handle)
            .chunk(op, index, &mut out)?
            .then_some(out))
    })
    .flatten();
    let Some(out) = chunk else {
        return CemBuffer::empty();
    };
    if !start.is_null() {
        // SAFETY: the caller supplied a non-null pointer to writable `uintptr_t` storage.
        unsafe { start.write(storage::CHUNK_ROOM) };
    }
    CemBuffer::from_vec(out)
}

/// Appends one piece a transfer the module streams to the stage the transfer `op` fills.
/// The returned UTF-8 buffer is empty on success and contains an error otherwise, as it does
/// once `op` is no longer outstanding.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call, which appends them on this thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_transfer_append(
    handle: u64,
    op: u32,
    bytes: *const u8,
    len: usize,
) -> CemBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this exported function's contract requires `bytes` to describe `len`
        // initialized bytes for this synchronous call.
        unsafe { borrowed(bytes, len) }.and_then(|piece| Ok(Host::find(handle).append(op, piece)?))
    }));
    match result {
        Ok(Ok(())) => CemBuffer::empty(),
        Ok(Err(error)) => CemBuffer::from_vec(error.marker().into_bytes()),
        Err(_) => CemBuffer::from_vec(
            binding::Failure::coded("EMBEDDED_INVARIANT", "the append panicked")
                .bridge()
                .into_bytes(),
        ),
    }
}

/// The name of the secret slot the store at `path` keeps its key in, which the host reads or fills
/// before `cem_open_path` (docs/spec/storage/cipher.md, Key), freed with `cem_buffer_free`; empty
/// for a path that is not UTF-8.
///
/// # Safety
///
/// `path` must be a valid NUL-terminated C string for this synchronous call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_store_slot(path: *const c_char) -> CemBuffer {
    // SAFETY: the caller's contract above.
    match unsafe { optional_string(path) } {
        Ok(Some(path)) => CemBuffer::from_vec(kernel::store_slot(&path).into_bytes()),
        _ => CemBuffer::empty(),
    }
}

/// docs/spec/sync/driver.yaml, Early: the URL, a NUL, then the header, freed with
/// `cem_buffer_free`; empty for a deployment the core refuses.
///
/// # Safety
///
/// Each must be a valid NUL-terminated C string for this synchronous call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_dial(deployment: *const c_char, header: *const c_char) -> CemBuffer {
    // SAFETY: the caller's contract above.
    let dialed = unsafe { (optional_string(deployment), optional_string(header)) };
    match dialed {
        (Ok(Some(deployment)), Ok(Some(header))) => dial(&deployment, header)
            .map_or_else(CemBuffer::empty, |dialed| {
                CemBuffer::from_vec(dialed.into_bytes())
            }),
        _ => CemBuffer::empty(),
    }
}

/// The value encoding of the Convex value the Convex JSON text `bytes` spells (`len` bytes of
/// UTF-8), in a buffer the host frees with `cem_buffer_free`.
///
/// On failure this returns an empty buffer whose `ptr` is null and writes a UTF-8 error into
/// `error` when it is non-null.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call. A non-null `error` must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_json_read(
    bytes: *const u8,
    len: usize,
    error: *mut CemBuffer,
) -> CemBuffer {
    ffi_result(error, || {
        // SAFETY: the caller's contract above.
        let text = unsafe { borrowed_text(bytes, len) }?;
        json_read(text)
    })
    .map_or_else(CemBuffer::empty, CemBuffer::from_vec)
}

/// The Convex JSON text of the value the `len` bytes at `bytes` encode, in a buffer the host frees
/// with `cem_buffer_free`.
///
/// On failure this returns an empty buffer whose `ptr` is null and writes a UTF-8 error into
/// `error` when it is non-null.
///
/// # Safety
///
/// As `cem_json_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_json_write(
    bytes: *const u8,
    len: usize,
    error: *mut CemBuffer,
) -> CemBuffer {
    ffi_result(error, || {
        // SAFETY: the caller's contract above.
        json_write(unsafe { borrowed(bytes, len) }?)
    })
    .map_or_else(CemBuffer::empty, |text| {
        CemBuffer::from_vec(text.into_bytes())
    })
}

/// Releases a buffer returned by this library.
///
/// # Safety
///
/// `buffer` must be an owned value returned by a `cem_*` function in this library and must not
/// have been freed previously. Empty buffers are always safe to pass.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_buffer_free(buffer: CemBuffer) {
    if buffer.capacity == 0 {
        return;
    }
    // SAFETY: `CemBuffer` values with non-zero capacity are created exclusively by
    // `CemBuffer::from_vec`; ownership is transferred exactly once to this function.
    unsafe {
        drop(Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.capacity));
    }
}

pub(crate) fn ffi_result<T>(
    error: *mut CemBuffer,
    operation: impl FnOnce() -> Result<T, BridgeError>,
) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(Ok(value)) => {
            write_error(error, CemBuffer::empty());
            Some(value)
        }
        Ok(Err(failure)) => {
            write_error(error, CemBuffer::from_vec(failure.marker().into_bytes()));
            None
        }
        Err(_) => {
            write_error(
                error,
                CemBuffer::from_vec(
                    binding::Failure::coded("EMBEDDED_INVARIANT", "the C call panicked")
                        .bridge()
                        .into_bytes(),
                ),
            );
            None
        }
    }
}

fn write_error(destination: *mut CemBuffer, value: CemBuffer) {
    if destination.is_null() {
        if value.capacity != 0 {
            // SAFETY: values passed here are freshly created by `CemBuffer::from_vec`, and a null
            // destination means ownership was not transferred to the foreign caller.
            unsafe {
                drop(Vec::from_raw_parts(value.ptr, value.len, value.capacity));
            }
        }
        return;
    }
    // SAFETY: the caller supplied a non-null out pointer to writable `CemBuffer` storage.
    unsafe {
        destination.write(value);
    }
}

unsafe fn required_string(value: *const c_char, label: &str) -> Result<String, BridgeError> {
    if value.is_null() {
        return Err(BridgeError::Protocol(format!("{label} must not be null")));
    }
    // SAFETY: the foreign caller guarantees a valid NUL-terminated string for non-null inputs.
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map(str::to_owned)
        .map_err(|error| BridgeError::Protocol(format!("{label} is not UTF-8: {error}")))
}

unsafe fn optional_string(value: *const c_char) -> Result<Option<String>, BridgeError> {
    if value.is_null() {
        return Ok(None);
    }
    // SAFETY: the foreign caller guarantees a valid NUL-terminated string for non-null inputs.
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map(|value| Some(value.to_owned()))
        .map_err(|error| BridgeError::Protocol(format!("string is not UTF-8: {error}")))
}

unsafe fn owned_bytes(bytes: *const u8, len: usize) -> Result<Vec<u8>, BridgeError> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if bytes.is_null() {
        return Err(BridgeError::Protocol(
            "request bytes are null with non-zero length".to_owned(),
        ));
    }
    // SAFETY: the foreign caller guarantees `bytes` points to `len` initialized bytes and keeps
    // them alive for the duration of this synchronous call.
    Ok(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec())
}

/// The host's builder of the documents a walk of rows hands it (`rows::Sink`): each callback
/// takes `context`, and a name or text is UTF-8 borrowed for the call alone.
#[repr(C)]
pub struct CemRowSink {
    pub context: *mut c_void,
    pub row: extern "C" fn(*mut c_void),
    pub field: extern "C" fn(*mut c_void, usize),
    pub key: extern "C" fn(*mut c_void, *const u8, usize),
    pub null: extern "C" fn(*mut c_void),
    pub boolean: extern "C" fn(*mut c_void, bool),
    pub number: extern "C" fn(*mut c_void, f64),
    pub bigint: extern "C" fn(*mut c_void, i64),
    pub string: extern "C" fn(*mut c_void, *const u8, usize),
    pub bytes: extern "C" fn(*mut c_void, *const u8, usize),
    pub commit_ts: extern "C" fn(*mut c_void),
    pub array: extern "C" fn(*mut c_void, usize),
    pub object: extern "C" fn(*mut c_void, usize),
    pub close: extern "C" fn(*mut c_void, u32, f64, bool, f64, *const f64),
    pub end: extern "C" fn(*mut c_void, u32, f64, bool, f64),
}

impl Sink for &CemRowSink {
    fn row(&mut self) {
        (self.row)(self.context);
    }
    fn field(&mut self, index: usize) {
        (self.field)(self.context, index);
    }
    fn key(&mut self, name: &str) {
        (self.key)(self.context, name.as_ptr(), name.len());
    }
    fn null(&mut self) {
        (self.null)(self.context);
    }
    fn boolean(&mut self, value: bool) {
        (self.boolean)(self.context, value);
    }
    fn number(&mut self, value: f64) {
        (self.number)(self.context, value);
    }
    fn bigint(&mut self, value: i64) {
        (self.bigint)(self.context, value);
    }
    fn string(&mut self, value: &str) {
        (self.string)(self.context, value.as_ptr(), value.len());
    }
    fn bytes(&mut self, value: &[u8]) {
        (self.bytes)(self.context, value.as_ptr(), value.len());
    }
    fn commit_ts(&mut self) {
        (self.commit_ts)(self.context);
    }
    fn array(&mut self, items: usize) {
        (self.array)(self.context, items);
    }
    fn object(&mut self, fields: usize) {
        (self.object)(self.context, fields);
    }
    fn close(&mut self, mark: Mark) {
        (self.close)(
            self.context,
            mark.depth,
            mark.bytes,
            mark.binary,
            mark.size,
            mark.records.as_ptr(),
        );
    }
    fn end(&mut self, mark: Mark) {
        (self.end)(self.context, mark.depth, mark.bytes, mark.binary, mark.size);
    }
}

/// Walks a page's rows into `sink`, answering whether every row was walked.
///
/// On failure this returns `false` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// `names` must point to `names_len` bytes of UTF-8 and `rows` to `rows_len` bytes, both for this
/// synchronous call; `sink` must point to a `CemRowSink` whose callbacks accept its `context`. A
/// non-null `error` must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_rows_walk(
    names: *const u8,
    names_len: usize,
    rows: *const u8,
    rows_len: usize,
    sink: *const CemRowSink,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: the caller's contract above.
        let (names, rows) =
            unsafe { (borrowed_text(names, names_len)?, borrowed(rows, rows_len)?) };
        // SAFETY: the caller's contract above.
        let Some(sink) = (unsafe { sink.as_ref() }) else {
            return Err(BridgeError::Protocol("the row sink is null".to_owned()));
        };
        Rows::walk(names, rows, &mut { sink })
            .map_err(|refusal| BridgeError::Protocol(refusal.to_string()))
    })
    .is_some()
}

/// Walks the one value `value` encodes, a call's result or a watch's answer or puts, into `sink`,
/// answering whether it was walked whole; `row`, `field` and `end` are never called.
///
/// On failure this returns `false` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// `value` must point to `value_len` bytes for this synchronous call; `sink` must point to a
/// `CemRowSink` whose callbacks accept its `context`. A non-null `error` must point to writable
/// `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_value_walk(
    value: *const u8,
    value_len: usize,
    sink: *const CemRowSink,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: the caller's contract above.
        let value = unsafe { borrowed(value, value_len)? };
        // SAFETY: the caller's contract above.
        let Some(sink) = (unsafe { sink.as_ref() }) else {
            return Err(BridgeError::Protocol("the value sink is null".to_owned()));
        };
        Values::walk(value, &mut { sink })
            .map_err(|refusal| BridgeError::Protocol(refusal.to_string()))
    })
    .is_some()
}

/// # Safety
///
/// A non-zero `len` needs `bytes` to point to `len` bytes that live for `'a`.
unsafe fn borrowed<'a>(bytes: *const u8, len: usize) -> Result<&'a [u8], BridgeError> {
    if len == 0 {
        return Ok(&[]);
    }
    if bytes.is_null() {
        return Err(BridgeError::Protocol(
            "bytes are null with non-zero length".to_owned(),
        ));
    }
    // SAFETY: the caller's contract above.
    Ok(unsafe { std::slice::from_raw_parts(bytes, len) })
}

/// # Safety
///
/// As `borrowed`.
unsafe fn borrowed_text<'a>(bytes: *const u8, len: usize) -> Result<&'a str, BridgeError> {
    // SAFETY: the caller's contract above.
    std::str::from_utf8(unsafe { borrowed(bytes, len)? })
        .map_err(|_| BridgeError::Protocol("text is not UTF-8".to_owned()))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn closed<T>() -> Result<T, binding::Failure> {
    Err(binding::Failure::coded(
        "EMBEDDED_STORE_ENDED",
        "the store's host thread has ended",
    ))
}

/// Bytes C lends a function for one call; `ptr` is null for an optional value that is absent.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CemSlice {
    pub ptr: *const u8,
    pub len: usize,
}

impl CemSlice {
    pub(crate) const fn of(bytes: &[u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        }
    }

    #[cfg(feature = "abi-jni")]
    pub(crate) fn maybe(bytes: Option<&[u8]>) -> Self {
        bytes.map_or(
            Self {
                ptr: ptr::null(),
                len: 0,
            },
            Self::of,
        )
    }
}

#[cfg(feature = "abi-jni")]
/// # Safety
///
/// A non-null `slice` points to `len` bytes for the call.
pub(crate) unsafe fn bytes(slice: CemSlice) -> Result<Vec<u8>, BridgeError> {
    // SAFETY: the caller's contract above.
    Ok(unsafe { borrowed(slice.ptr, slice.len) }?.to_vec())
}

#[cfg(feature = "abi-jni")]
/// # Safety
///
/// As `bytes`.
pub(crate) unsafe fn text(slice: CemSlice) -> Result<String, BridgeError> {
    // SAFETY: the caller's contract above.
    String::from_utf8(unsafe { bytes(slice) }?)
        .map_err(|_| BridgeError::Protocol("text is not UTF-8".to_owned()))
}

/// # Safety
///
/// As `bytes`.
#[cfg(feature = "abi-jni")]
pub(crate) unsafe fn optional_text(slice: CemSlice) -> Result<Option<String>, BridgeError> {
    if slice.ptr.is_null() {
        return Ok(None);
    }
    // SAFETY: the caller's contract above.
    unsafe { text(slice) }.map(Some)
}

#[cfg(feature = "abi-jni")]
/// # Safety
///
/// A non-zero `len` needs `pointer` to point to `len` values of `T` that live for `'a`.
pub(crate) unsafe fn items<'a, T>(pointer: *const T, len: usize) -> Result<&'a [T], BridgeError> {
    if len == 0 {
        return Ok(&[]);
    }
    if pointer.is_null() {
        return Err(BridgeError::Protocol(
            "items are null with non-zero length".to_owned(),
        ));
    }
    // SAFETY: the caller's contract above.
    Ok(unsafe { std::slice::from_raw_parts(pointer, len) })
}
