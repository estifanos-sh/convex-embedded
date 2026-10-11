use std::{
    ffi::{c_char, CStr, CString},
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
    sync::OnceLock,
};

use crate::{
    clock_read, close_handle, delete_path, export_file, file_append, file_chunk, frame, open_path,
    request_bytes, BridgeError,
};

/// Owned byte buffer returned across the C ABI.
#[repr(C)]
pub struct CemBuffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub capacity: usize,
}

impl CemBuffer {
    fn from_vec(bytes: Vec<u8>) -> Self {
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

#[unsafe(no_mangle)]
pub extern "C" fn cem_bridge_contract_id() -> *const c_char {
    contract_string(storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID)
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_wire_contract_id() -> *const c_char {
    contract_string(storage::CURRENT_WIRE_CONTRACT_ID)
}

#[unsafe(no_mangle)]
pub extern "C" fn cem_storage_binding_contract_id() -> *const c_char {
    contract_string(storage::CURRENT_STORAGE_BINDING_CONTRACT_ID)
}

fn contract_string(value: &str) -> *const c_char {
    static MOBILE: OnceLock<CString> = OnceLock::new();
    static STORAGE: OnceLock<CString> = OnceLock::new();
    static WIRE: OnceLock<CString> = OnceLock::new();
    let slot = match value {
        storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID => &MOBILE,
        storage::CURRENT_STORAGE_BINDING_CONTRACT_ID => &STORAGE,
        storage::CURRENT_WIRE_CONTRACT_ID => &WIRE,
        _ => unreachable!("only generated contract IDs cross the mobile C ABI"),
    };
    slot.get_or_init(|| CString::new(value).expect("contract IDs contain no NUL bytes"))
        .as_ptr()
}

/// Open a store and return its opaque registry handle.
///
/// On failure this returns `0` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// `path` must be a valid NUL-terminated C string. Each non-null optional string must also be a
/// valid NUL-terminated C string. A non-null `error` must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_open_path(
    path: *const c_char,
    selector_key: *const c_char,
    default_identity_key: *const c_char,
    error: *mut CemBuffer,
) -> u64 {
    ffi_result(error, || {
        // SAFETY: this exported function's contract requires each non-null input to be a valid,
        // NUL-terminated C string for the duration of this synchronous call.
        let path = unsafe { required_string(path, "path")? };
        // SAFETY: same foreign-caller contract as above; null represents `None`.
        let selector_key = unsafe { optional_string(selector_key)? };
        // SAFETY: same foreign-caller contract as above; null represents `None`.
        let default_identity_key = unsafe { optional_string(default_identity_key)? };
        open_path(path, selector_key, default_identity_key)
    })
    .unwrap_or(0)
}

/// Dispatch one encoded call and return its encoded reply.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes. The input only
/// needs to remain valid for this synchronous call because it is copied before dispatch, and the
/// copy is the request a store job owns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_request(handle: u64, bytes: *const u8, len: usize) -> CemBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this exported function's contract requires `bytes` to describe `len`
        // initialized bytes for this synchronous call. Copying immediately prevents a borrowed
        // foreign lifetime from escaping into the Rust host.
        unsafe { owned_bytes(bytes, len) }.map(|bytes| request_bytes(handle, bytes))
    }));
    match result {
        Ok(Ok(bytes)) => CemBuffer::from_vec(bytes),
        Ok(Err(error)) => CemBuffer::from_vec(error.marker().into_bytes()),
        Err(_) => CemBuffer::from_vec(b"mobile request panicked".to_vec()),
    }
}

/// Hand the replication client one UTF-8 frame its socket received, waiting until the actor has
/// taken it, and answer whether the actor still reads frames. Only the socket's own receive
/// thread calls it, never one that runs store jobs.
///
/// On failure this returns `false` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call; they are copied into the frame the actor owns. A non-null `error` must point
/// to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_frame(
    handle: u64,
    bytes: *const u8,
    len: usize,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: this exported function's contract requires `bytes` to describe `len`
        // initialized bytes for this synchronous call.
        let message = String::from_utf8(unsafe { owned_bytes(bytes, len) }?)
            .map_err(|_| BridgeError::Protocol("a frame is not UTF-8".to_owned()))?;
        frame(handle, message)
    })
    .unwrap_or(false)
}

/// Read the in-memory monotonic clock without posting database I/O.
///
/// On failure this returns `NaN` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// A non-null `error` must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_clock_read_value(handle: u64, error: *mut CemBuffer) -> f64 {
    ffi_result(error, || clock_read(handle)).unwrap_or(f64::NAN)
}

/// Delete the store at `path`, refused while any store holds it open. The returned UTF-8 buffer
/// is empty on success and contains an error otherwise.
///
/// # Safety
///
/// `path` must be a valid NUL-terminated C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_delete_path(path: *const c_char) -> CemBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this exported function's contract requires `path` to be a valid,
        // NUL-terminated C string for the duration of this synchronous call.
        let path = unsafe { required_string(path, "path")? };
        delete_path(&path)
    }));
    match result {
        Ok(Ok(())) => CemBuffer::empty(),
        Ok(Err(error)) => CemBuffer::from_vec(error.marker().into_bytes()),
        Err(_) => CemBuffer::from_vec(b"mobile delete panicked".to_vec()),
    }
}

/// Write the bytes of the file `key` names to `path`, answering whether the store holds them.
///
/// On failure this returns `false` and writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// `key` and `path` must be valid NUL-terminated C strings. A non-null `error` must point to
/// writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_export_file(
    handle: u64,
    key: *const c_char,
    path: *const c_char,
    error: *mut CemBuffer,
) -> bool {
    ffi_result(error, || {
        // SAFETY: this exported function's contract requires both inputs to be valid,
        // NUL-terminated C strings for the duration of this synchronous call.
        let key = unsafe { required_string(key, "key")? };
        // SAFETY: same foreign-caller contract as above.
        let path = unsafe { required_string(path, "path")? };
        export_file(handle, key, path)
    })
    .unwrap_or(false)
}

/// The `index`th chunk of the file content `content` names, for an upload the module streams.
///
/// Past the last chunk, or on failure, this returns an empty buffer whose `ptr` is null; on
/// failure it also writes a UTF-8 error into `error` when it is non-null.
///
/// # Safety
///
/// A non-null `error` must point to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_file_chunk(
    handle: u64,
    content: i64,
    index: u32,
    error: *mut CemBuffer,
) -> CemBuffer {
    ffi_result(error, || file_chunk(handle, content, index))
        .flatten()
        .map_or_else(CemBuffer::empty, CemBuffer::from_vec)
}

/// Append one piece a download the module streams received to the stage `stage` names. The
/// returned UTF-8 buffer is empty on success and contains an error otherwise.
///
/// # Safety
///
/// When `len` is non-zero, `bytes` must point to at least `len` initialized bytes for this
/// synchronous call; they are copied before the store job that appends them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_file_append(
    handle: u64,
    stage: i64,
    bytes: *const u8,
    len: usize,
) -> CemBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: this exported function's contract requires `bytes` to describe `len`
        // initialized bytes for this synchronous call.
        unsafe { owned_bytes(bytes, len) }.and_then(|piece| file_append(handle, stage, piece))
    }));
    match result {
        Ok(Ok(())) => CemBuffer::empty(),
        Ok(Err(error)) => CemBuffer::from_vec(error.marker().into_bytes()),
        Err(_) => CemBuffer::from_vec(b"mobile append panicked".to_vec()),
    }
}

/// Close a store. The returned UTF-8 buffer is empty on success and contains an error otherwise.
#[unsafe(no_mangle)]
pub extern "C" fn cem_close(handle: u64) -> CemBuffer {
    match catch_unwind(AssertUnwindSafe(|| close_handle(handle))) {
        Ok(Ok(())) => CemBuffer::empty(),
        Ok(Err(error)) => CemBuffer::from_vec(error.marker().into_bytes()),
        Err(_) => CemBuffer::from_vec(b"mobile close panicked".to_vec()),
    }
}

/// Release a buffer returned by this library.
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

fn ffi_result<T>(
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
                CemBuffer::from_vec(b"mobile FFI call panicked".to_vec()),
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
