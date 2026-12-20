mod hold;
mod performer;

use std::{
    ffi::{CStr, c_char, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

use binding::values::Sink;
use binding::values::Values;
use pack::Renamed;

pub use hold::*;
pub use performer::CemPerformer;

use super::{BridgeError, dial, json_read, open};
use crate::{Answer, Host, Settled as Settle};

/// docs/spec/runtime/host.yaml, Lent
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

/// # Safety
/// docs/spec/runtime/host.yaml, Shim, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_admit(
    bridge: *const c_char,
    wire: *const c_char,
    storage: *const c_char,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// docs/spec/runtime/host.yaml, Settled
pub type CemSettle = extern "C" fn(*mut c_void, CemBuffer);

/// docs/spec/runtime/host.yaml, Settled
struct Settled {
    context: *mut c_void,
    settle: CemSettle,
}

// SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// docs/spec/runtime/host.yaml, Opened, Settled
pub type CemOpened = extern "C" fn(*mut c_void, u64, CemBuffer);

struct Opened {
    context: *mut c_void,
    settle: CemOpened,
}

// SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// # Safety
/// docs/spec/runtime/host.yaml, Opened, Lent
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
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    let key = unsafe { key.cast::<[u8; 32]>().read_unaligned() };
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    let performer = unsafe { performer.as_ref() }.map(|table| {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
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
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        let parsed = (|| {
            // SAFETY: docs/spec/runtime/host.yaml, Lent
            let path = unsafe { required_string(path, "path")? };
            // SAFETY: docs/spec/runtime/host.yaml, Lent
            let selector_key = unsafe { optional_string(selector_key)? };
            // SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// # Safety
/// docs/spec/runtime/host.yaml, Apart, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_delete_path(
    path: *const c_char,
    context: *mut c_void,
    settle: CemSettle,
) {
    let deleted = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        match unsafe { required_string(path, "path") } {
            Ok(path) => crate::delete(path, deleted),
            Err(error) => deleted.send(Err(error.failure())),
        }
    }))
    .ok();
}

/// docs/spec/runtime/host.yaml, Placed
#[repr(C)]
pub struct CemFile {
    pub name: *const c_char,
    pub from: *const c_char,
}

/// docs/spec/runtime/host.yaml, Placed
#[repr(C)]
pub struct CemPlacement {
    pub graph: CemSlice,
    pub schema: CemSlice,
    pub store: CemSlice,
}

/// docs/spec/runtime/host.yaml, Placed, Settled
pub type CemPlaced = extern "C" fn(*mut c_void, *const CemPlacement, CemBuffer);

struct PlaceReply {
    context: *mut c_void,
    settle: CemPlaced,
}

// SAFETY: docs/spec/runtime/host.yaml, Lent
unsafe impl Send for PlaceReply {}

impl PlaceReply {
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

/// # Safety
/// docs/spec/runtime/host.yaml, Placed, Lent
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
    let placed = PlaceReply { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        let parsed = (|| {
            // SAFETY: docs/spec/runtime/host.yaml, Lent
            let (dir, origin) = unsafe {
                (
                    required_string(dir, "dir")?,
                    required_string(origin, "origin")?,
                )
            };
            let mut renamed = Vec::with_capacity(count);
            // SAFETY: docs/spec/runtime/host.yaml, Lent
            for file in unsafe { listed(files, count)? } {
                // SAFETY: docs/spec/runtime/host.yaml, Lent
                let (name, from) = unsafe {
                    (
                        required_string(file.name, "file name")?,
                        required_string(file.from, "file origin")?,
                    )
                };
                renamed.push((name, from));
            }
            // SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// # Safety
/// docs/spec/runtime/host.yaml, Placed, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_map(root: *const c_char, context: *mut c_void, settle: CemPlaced) {
    let placed = PlaceReply { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        match unsafe { required_string(root, "root") } {
            Ok(root) => crate::map(root, placed),
            Err(error) => placed.send(Err(error.failure())),
        }
    }))
    .ok();
}

/// # Safety
/// docs/spec/runtime/host.yaml, Lent
unsafe fn listed<'a>(files: *const CemFile, count: usize) -> Result<&'a [CemFile], BridgeError> {
    if count == 0 {
        return Ok(&[]);
    }
    if files.is_null() {
        return Err(BridgeError::Protocol(
            "files are null with a non-zero count".to_owned(),
        ));
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    Ok(unsafe { std::slice::from_raw_parts(files, count) })
}

/// # Safety
/// docs/spec/runtime/host.yaml, Placed, Lent
unsafe fn built(origin: String, assets: *mut c_void) -> Box<dyn pack::Origin + Send> {
    cfg_select! {
        all(target_os = "android", feature = "abi-jni") => {
            if !assets.is_null() {
                // SAFETY: docs/spec/runtime/host.yaml, Lent
                return Box::new(unsafe { super::jni::Assets::new(assets.cast(), origin) });
            }
        }
        _ => {
            let _ = assets;
        }
    }
    Box::new(pack::Directory::new(origin))
}

/// # Safety
/// docs/spec/runtime/host.yaml, Closed, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_close(handle: u64, context: *mut c_void, settle: CemSettle) {
    let stopped = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || Host::find(handle).close(stopped))).ok();
}

/// # Safety
/// docs/spec/runtime/host.yaml, Leased, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_suspend(handle: u64, context: *mut c_void, settle: CemSettle) {
    let settled = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || {
        Host::find(handle).suspend(settled);
    }))
    .ok();
}

/// # Safety
/// docs/spec/runtime/host.yaml, Leased, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_resume(handle: u64, context: *mut c_void, settle: CemSettle) {
    let resumed = Settled { context, settle }.once();
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || Host::find(handle).resume(resumed))).ok();
}

/// # Safety
/// docs/spec/runtime/host.yaml, Numbered, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_call(
    handle: u64,
    bytes: *const u8,
    len: usize,
    context: *mut c_void,
    settle: CemSettle,
) {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    let request = unsafe { borrowed(bytes, len) };
    // docs/spec/runtime/host.yaml, Settled
    let settled = Settled { context, settle };
    let answer = Answer::new(Box::new(move |reply| settled.send(reply.join())));
    #[expect(
        clippy::unused_result_ok,
        reason = "a panic drops the answer unsent, which answers the caller \
            `EMBEDDED_INVARIANT` (docs/spec/errors/codes.yaml, Bridged); nothing else crosses the C ABI"
    )]
    catch_unwind(AssertUnwindSafe(move || match request {
        Ok(bytes) => Host::find(handle).call(bytes, answer),
        Err(error) => answer.send(binding::Reply::failed(&error.failure())),
    }))
    .ok();
}

/// # Safety
/// docs/spec/runtime/host.yaml, Numbered, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_give(
    handle: u64,
    bytes: *const u8,
    len: usize,
    error: *mut CemBuffer,
) -> u32 {
    ffi_result(error, || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        Ok(Host::find(handle).give_encoded(unsafe { borrowed(bytes, len) }?)?)
    })
    .unwrap_or(0)
}

/// docs/spec/search/vector.yaml, Pressure
#[unsafe(no_mangle)]
pub extern "C" fn cem_pressed(handle: u64) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a closed store holds nothing to release, and a panic is the store's own to report"
    )]
    catch_unwind(AssertUnwindSafe(|| {
        Host::find(handle)
            .give(vec![binding::CoreInput::Pressed])
            .ok()
    }))
    .ok();
}

/// docs/spec/runtime/host.yaml, Named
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

/// # Safety
/// docs/spec/runtime/host.yaml, Framed, Lent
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
        // SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// # Safety
/// docs/spec/runtime/host.yaml, Chunked, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_export_file(
    handle: u64,
    op: u32,
    size: u64,
    path: *const c_char,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        let path = unsafe { required_string(path, "path")? };
        Ok(Host::find(handle).export(op, size, &path)?)
    })
    .unwrap_or(false)
}

/// # Safety
/// docs/spec/runtime/host.yaml, Chunked, Lent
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
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        unsafe { start.write(storage::CHUNK_ROOM) };
    }
    CemBuffer::from_vec(out)
}

/// # Safety
/// docs/spec/runtime/host.yaml, Chunked, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_transfer_append(
    handle: u64,
    op: u32,
    bytes: *const u8,
    len: usize,
) -> CemBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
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

/// # Safety
/// docs/spec/storage/cipher.md, Key; docs/spec/runtime/host.yaml, Opened, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_store_slot(path: *const c_char) -> CemBuffer {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    match unsafe { optional_string(path) } {
        Ok(Some(path)) => CemBuffer::from_vec(kernel::store_slot(&path).into_bytes()),
        _ => CemBuffer::empty(),
    }
}

/// # Safety
/// docs/spec/sync/driver.yaml, Early; docs/spec/runtime/host.yaml, Shim, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_dial(deployment: *const c_char, header: *const c_char) -> CemBuffer {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    let dialed = unsafe { (optional_string(deployment), optional_string(header)) };
    match dialed {
        (Ok(Some(deployment)), Ok(Some(header))) => dial(&deployment, header)
            .map_or_else(CemBuffer::empty, |dialed| {
                CemBuffer::from_vec(dialed.into_bytes())
            }),
        _ => CemBuffer::empty(),
    }
}

/// # Safety
/// docs/spec/runtime/host.yaml, Shim, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_json_read(
    bytes: *const u8,
    len: usize,
    error: *mut CemBuffer,
) -> CemBuffer {
    ffi_result(error, || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        let text = unsafe { borrowed_text(bytes, len) }?;
        json_read(text)
    })
    .map_or_else(CemBuffer::empty, CemBuffer::from_vec)
}

/// # Safety
/// docs/spec/runtime/calls.yaml, Coded; docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/host.yaml, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_failure(code: *const c_char, message: *const c_char) -> CemBuffer {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    let coded = unsafe { (optional_string(code), optional_string(message)) };
    let (code, message) = match coded {
        (Ok(code), Ok(message)) => (
            code.or_else(|| Some("EMBEDDED_RUNTIME".to_owned())),
            message.unwrap_or_default(),
        ),
        _ => (
            Some("EMBEDDED_RUNTIME".to_owned()),
            "the failure carried no message".to_owned(),
        ),
    };
    let failure = match code {
        Some(code) => binding::Failure::coded(&code, message),
        None => binding::Failure::plain(message),
    };
    CemBuffer::from_vec(failure.bridge().into_bytes())
}

/// # Safety
/// docs/spec/runtime/host.yaml, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_buffer_free(buffer: CemBuffer) {
    if buffer.capacity == 0 {
        return;
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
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
            // SAFETY: docs/spec/runtime/host.yaml, Lent
            unsafe {
                drop(Vec::from_raw_parts(value.ptr, value.len, value.capacity));
            }
        }
        return;
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    unsafe {
        destination.write(value);
    }
}

unsafe fn required_string(value: *const c_char, label: &str) -> Result<String, BridgeError> {
    if value.is_null() {
        return Err(BridgeError::Protocol(format!("{label} must not be null")));
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map(str::to_owned)
        .map_err(|error| BridgeError::Protocol(format!("{label} is not UTF-8: {error}")))
}

unsafe fn optional_string(value: *const c_char) -> Result<Option<String>, BridgeError> {
    if value.is_null() {
        return Ok(None);
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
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
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    Ok(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec())
}

/// docs/spec/runtime/calls.yaml, Walked; docs/spec/runtime/host.yaml, Shim
#[repr(C)]
pub struct CemRowSink {
    pub context: *mut c_void,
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
    pub close: extern "C" fn(*mut c_void),
}

impl Sink for &CemRowSink {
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
    fn close(&mut self) {
        (self.close)(self.context);
    }
}

/// # Safety
/// docs/spec/runtime/calls.yaml, Walked; docs/spec/runtime/host.yaml, Shim, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_value_walk(
    value: *const u8,
    value_len: usize,
    sink: *const CemRowSink,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        let value = unsafe { borrowed(value, value_len)? };
        // SAFETY: docs/spec/runtime/host.yaml, Lent
        let Some(sink) = (unsafe { sink.as_ref() }) else {
            return Err(BridgeError::Protocol("the value sink is null".to_owned()));
        };
        Values::walk(value, &mut { sink })
            .map_err(|refusal| BridgeError::Protocol(refusal.to_string()))
    })
    .is_some()
}

/// # Safety
/// docs/spec/runtime/host.yaml, Lent
unsafe fn borrowed<'a>(bytes: *const u8, len: usize) -> Result<&'a [u8], BridgeError> {
    if len == 0 {
        return Ok(&[]);
    }
    if bytes.is_null() {
        return Err(BridgeError::Protocol(
            "bytes are null with non-zero length".to_owned(),
        ));
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    Ok(unsafe { std::slice::from_raw_parts(bytes, len) })
}

/// # Safety
/// docs/spec/runtime/host.yaml, Lent
unsafe fn borrowed_text<'a>(bytes: *const u8, len: usize) -> Result<&'a str, BridgeError> {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    std::str::from_utf8(unsafe { borrowed(bytes, len)? })
        .map_err(|_| BridgeError::Protocol("text is not UTF-8".to_owned()))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn closed<T>() -> Result<T, binding::Failure> {
    // docs/spec/errors/codes.yaml, Bridged
    Err(if std::thread::panicking() {
        binding::Failure::coded("EMBEDDED_INVARIANT", "the call panicked")
    } else {
        binding::Failure::coded("EMBEDDED_STORE_ENDED", "the store's host thread has ended")
    })
}

/// docs/spec/runtime/host.yaml, Lent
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
/// docs/spec/runtime/host.yaml, Lent
pub(crate) unsafe fn bytes(slice: CemSlice) -> Result<Vec<u8>, BridgeError> {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    Ok(unsafe { borrowed(slice.ptr, slice.len) }?.to_vec())
}

#[cfg(feature = "abi-jni")]
/// # Safety
/// docs/spec/runtime/host.yaml, Lent
pub(crate) unsafe fn text(slice: CemSlice) -> Result<String, BridgeError> {
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    String::from_utf8(unsafe { bytes(slice) }?)
        .map_err(|_| BridgeError::Protocol("text is not UTF-8".to_owned()))
}

/// # Safety
/// docs/spec/runtime/host.yaml, Lent
#[cfg(feature = "abi-jni")]
pub(crate) unsafe fn optional_text(slice: CemSlice) -> Result<Option<String>, BridgeError> {
    if slice.ptr.is_null() {
        return Ok(None);
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    unsafe { text(slice) }.map(Some)
}

#[cfg(feature = "abi-jni")]
/// # Safety
/// docs/spec/runtime/host.yaml, Lent
pub(crate) unsafe fn items<'a, T>(pointer: *const T, len: usize) -> Result<&'a [T], BridgeError> {
    if len == 0 {
        return Ok(&[]);
    }
    if pointer.is_null() {
        return Err(BridgeError::Protocol(
            "items are null with non-zero length".to_owned(),
        ));
    }
    // SAFETY: docs/spec/runtime/host.yaml, Lent
    Ok(unsafe { std::slice::from_raw_parts(pointer, len) })
}

#[cfg(feature = "diagnostics")]
#[unsafe(no_mangle)]
pub extern "C" fn cem_tally(out: &mut [u64; 8]) {
    *out = crate::tally::read();
}

/// docs/spec/runtime/host.yaml, Framed
#[cfg(feature = "diagnostics")]
#[unsafe(no_mangle)]
pub extern "C" fn cem_gate(closed: bool) {
    crate::tally::gate(closed);
}
