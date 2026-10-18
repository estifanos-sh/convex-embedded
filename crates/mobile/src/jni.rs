#![expect(
    unreachable_pub,
    reason = "Android resolves these exported JNI entry points by their stable symbol names"
)]

use std::panic::{catch_unwind, AssertUnwindSafe};

use jni::{
    errors::JniError,
    jni_sig, jni_str,
    objects::{JByteArray, JByteBuffer, JClass, JLongArray, JString, JValue},
    refs::Reference as _,
    strings::JNIString,
    sys::{jboolean, jbyte, jdouble, jint, jlong, jobject, jstring},
    Env, EnvUnowned, Outcome,
};

use crate::{
    clock_read, close_handle, delete_path, export_file, file_append, file_body, file_chunk,
    file_chunks, frame, host::Body, open_path, request_bytes, BridgeError,
};

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_bridgeContractId<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jstring {
    contract(env, storage::CURRENT_MOBILE_BRIDGE_CONTRACT_ID)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_wireContractId<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jstring {
    contract(env, storage::CURRENT_WIRE_CONTRACT_ID)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_storageBindingContractId<'local>(
    env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jstring {
    contract(env, storage::CURRENT_STORAGE_BINDING_CONTRACT_ID)
}

fn contract(mut env: EnvUnowned<'_>, id: &str) -> jstring {
    bridge(&mut env, "contract read", &mut |env| {
        env.new_string(id)
            .map(JString::into_raw)
            .map_err(|error| format!("contract id allocation failed: {error}"))
    })
}

// Handles count up from one, so a negative or zero jlong is the unknown handle 0.
fn store(handle: jlong) -> u64 {
    u64::try_from(handle).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_open<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
    selector_key: JString<'local>,
    default_identity_key: JString<'local>,
) -> jlong {
    bridge(&mut env, "open", &mut |env| {
        let opened = (|| {
            let path = java_string(env, &path, "path")?
                .ok_or_else(|| BridgeError::Protocol("path must not be null".to_owned()))?;
            let selector_key = java_string(env, &selector_key, "selectorKey")?;
            let default_identity_key =
                java_string(env, &default_identity_key, "defaultIdentityKey")?;
            let handle = open_path(path, selector_key, default_identity_key)?;
            jlong::try_from(handle)
                .map_err(|_| BridgeError::Closed("mobile store handle space exhausted".to_owned()))
        })();
        opened.map_err(|error| error.marker())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_call<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    request: JByteBuffer<'local>,
) -> jobject {
    bridge(&mut env, "request", &mut |env| {
        let request = direct_bytes(env, &request, None).map_err(|error| error.marker())?;
        let response = request_bytes(store(handle), request);
        direct(env, &response)
            .map(JByteBuffer::into_raw)
            .map_err(|error| {
                BridgeError::Host(format!("response allocation failed: {error}")).to_string()
            })
    })
}

/// The bytes of the direct buffer `buffer`, its first `len` when given, else all it holds, read
/// in place where the module's buffer holds them.
fn direct_bytes<'buffer>(
    env: &Env<'_>,
    buffer: &'buffer JByteBuffer<'_>,
    len: Option<usize>,
) -> Result<&'buffer [u8], BridgeError> {
    let invalid = |error: jni::errors::Error| {
        BridgeError::Protocol(format!("the bytes are not a direct buffer: {error}"))
    };
    let address = env.get_direct_buffer_address(buffer).map_err(invalid)?;
    let capacity = env.get_direct_buffer_capacity(buffer).map_err(invalid)?;
    let len = len.unwrap_or(capacity);
    if len > capacity {
        return Err(BridgeError::Protocol(format!(
            "{len} bytes exceed the buffer's {capacity}"
        )));
    }
    if len == 0 {
        return Ok(&[]);
    }
    // SAFETY: the JVM answered `address` as the start of a direct buffer of `capacity` bytes,
    // which the module keeps alive for this synchronous call, and `len` is within it.
    Ok(unsafe { std::slice::from_raw_parts(address, len) })
}

/// `bytes` as the JVM's signed bytes, the same bits.
fn signed(bytes: &[u8]) -> &[jbyte] {
    // SAFETY: `u8` and `jbyte` (`i8`) have one size and alignment, and every bit pattern is valid
    // in both.
    unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
}

/// The JVM's signed bytes `bytes` as unsigned ones, the same bits.
fn unsigned(bytes: &[jbyte]) -> &[u8] {
    // SAFETY: as `signed`.
    unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
}

/// Hands the replication driver one frame of `socket`, waiting until it took it on its credit;
/// whether it still reads. Only the socket's reader thread calls it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_frame<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    socket: jint,
    message: JString<'local>,
) -> jboolean {
    bridge(&mut env, "frame", &mut |env| {
        let message = java_string(env, &message, "message")
            .and_then(|message| {
                message.ok_or_else(|| BridgeError::Protocol("message must not be null".to_owned()))
            })
            .map_err(|error| error.marker())?;
        let socket = u32::try_from(socket).map_err(|_| {
            BridgeError::Protocol("socket must not be negative".to_owned()).marker()
        })?;
        frame(store(handle), socket, message).map_err(|error| error.marker())
    })
}

/// `bytes` in a direct `ByteBuffer` the JVM owns, which the module hands to JavaScript as an
/// `ArrayBuffer` over the same memory: the reply's one copy on its way out.
fn direct<'local>(env: &mut Env<'local>, bytes: &[u8]) -> jni::errors::Result<JByteBuffer<'local>> {
    let len =
        i32::try_from(bytes.len()).map_err(|_| jni::errors::Error::JniCall(JniError::NoMemory))?;
    let buffer = env
        .call_static_method(
            jni_str!("java/nio/ByteBuffer"),
            jni_str!("allocateDirect"),
            jni_sig!("(I)Ljava/nio/ByteBuffer;"),
            &[JValue::Int(len)],
        )?
        .l()?;
    let buffer = env.cast_local::<JByteBuffer>(buffer)?;
    let address = env.get_direct_buffer_address(&buffer)?;
    // SAFETY: `allocateDirect` answered a buffer of exactly `bytes.len()` bytes at `address`, which
    // nothing else holds yet.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), address, bytes.len()) };
    Ok(buffer)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_clockRead<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jdouble {
    let mut value = f64::NAN;
    bridge(&mut env, "clock read", &mut |_| {
        value = clock_read(store(handle)).map_err(|error| error.to_string())?;
        Ok(())
    });
    value
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_delete<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
) {
    bridge(&mut env, "delete", &mut |env| {
        let deleted = (|| {
            let path = java_string(env, &path, "path")?
                .ok_or_else(|| BridgeError::Protocol("path must not be null".to_owned()))?;
            delete_path(&path)
        })();
        deleted.map_err(|error| error.marker())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_exportFile<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    key: JString<'local>,
    path: JString<'local>,
) -> jboolean {
    bridge(&mut env, "export", &mut |env| {
        let exported = (|| {
            let key = java_string(env, &key, "key")?
                .ok_or_else(|| BridgeError::Protocol("key must not be null".to_owned()))?;
            let path = java_string(env, &path, "path")?
                .ok_or_else(|| BridgeError::Protocol("path must not be null".to_owned()))?;
            export_file(store(handle), &key, &path)
        })();
        exported.map_err(|error| error.marker())
    })
}

/// The `index`th chunk of the file content `content` names, in a direct buffer the JVM owns
/// ready to read (position 0, limit its length), or null past the last. The chunk is read on this
/// thread under the store's lock and copied into `reuse` when it holds that many bytes, so a
/// transfer allocates one buffer for its chunks of one size, else into a new buffer.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileChunk<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    content: jlong,
    index: jint,
    reuse: JByteBuffer<'local>,
) -> jobject {
    bridge(&mut env, "file chunk", &mut |env| {
        let index = u32::try_from(index)
            .map_err(|_| BridgeError::Protocol(format!("{index} is no chunk index")).marker())?;
        let mut out = Vec::new();
        if !file_chunk(store(handle), content, index, &mut out).map_err(|error| error.marker())? {
            return Ok(std::ptr::null_mut());
        }
        refill(env, &reuse, &out[storage::CHUNK_ROOM..]).map_err(|error| {
            BridgeError::Host(format!("chunk allocation failed: {error}")).to_string()
        })
    })
}

/// `bytes` in `reuse` when it holds that many, else in a new direct buffer, ready to read.
fn refill<'local>(
    env: &mut Env<'local>,
    reuse: &JByteBuffer<'local>,
    bytes: &[u8],
) -> jni::errors::Result<jobject> {
    let fits = !reuse.is_null() && env.get_direct_buffer_capacity(reuse)? >= bytes.len();
    if !fits {
        return direct(env, bytes).map(JByteBuffer::into_raw);
    }
    let address = env.get_direct_buffer_address(reuse)?;
    // SAFETY: `reuse` is a direct buffer of at least `bytes.len()` bytes at `address`, which the
    // module hands back only between the reads of the chunks it holds.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), address, bytes.len()) };
    let len =
        i32::try_from(bytes.len()).map_err(|_| jni::errors::Error::JniCall(JniError::NoMemory))?;
    env.call_method(
        reuse,
        jni_str!("clear"),
        jni_sig!("()Ljava/nio/Buffer;"),
        &[],
    )?;
    env.call_method(
        reuse,
        jni_str!("limit"),
        jni_sig!("(I)Ljava/nio/Buffer;"),
        &[JValue::Int(len)],
    )?;
    Ok(reuse.as_raw())
}

/// The content id and size of the bytes the file `key` names, or null when the store holds none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileBody<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    key: JString<'local>,
) -> jobject {
    bridge(&mut env, "file body", &mut |env| {
        let body = (|| {
            let key = java_string(env, &key, "key")?
                .ok_or_else(|| BridgeError::Protocol("key must not be null".to_owned()))?;
            file_body(store(handle), &key)
        })()
        .map_err(|error| error.marker())?;
        let Some(body) = body else {
            return Ok(std::ptr::null_mut());
        };
        let pair = (|| {
            let pair = JLongArray::new(env, 2)?;
            let content = jlong::try_from(body.content)
                .map_err(|_| jni::errors::Error::JniCall(JniError::InvalidArguments))?;
            let size = jlong::try_from(body.size)
                .map_err(|_| jni::errors::Error::JniCall(JniError::InvalidArguments))?;
            pair.set_region(env, 0, &[content, size])?;
            Ok::<_, jni::errors::Error>(pair)
        })()
        .map_err(|error| BridgeError::Host(format!("file body failed: {error}")).to_string())?;
        Ok(pair.into_raw())
    })
}

/// Reads the `size` bytes of the content `content` names into `target`, which holds exactly
/// that many, a chunk under the store's lock at a time with no copy between: whether they were
/// all there, a file deleted between two chunks reading as absent.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileFill<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    content: jlong,
    size: jlong,
    target: JByteArray<'local>,
) -> jboolean {
    bridge(&mut env, "file fill", &mut |env| {
        let body = (|| {
            let content = u64::try_from(content)
                .map_err(|_| BridgeError::Protocol(format!("{content} names no file content")))?;
            let size = u64::try_from(size)
                .map_err(|_| BridgeError::Protocol(format!("{size} is no file size")))?;
            let held = target
                .len(env)
                .map_err(|error| BridgeError::Protocol(format!("no target array: {error}")))?;
            if held as u64 != size {
                return Err(BridgeError::Protocol(format!(
                    "a {held}-byte array cannot hold {size} bytes"
                )));
            }
            Ok(Body { content, size })
        })()
        .map_err(|error| error.marker())?;
        let mut at = 0usize;
        let mut written = Ok(());
        let whole = file_chunks(store(handle), body, &mut |chunk| {
            if written.is_err() {
                return;
            }
            written = jni::sys::jsize::try_from(at)
                .map_err(|_| jni::errors::Error::JniCall(JniError::InvalidArguments))
                .and_then(|start| target.set_region(env, start, signed(chunk)));
            at += chunk.len();
        })
        .map_err(|error| error.marker())?;
        written
            .map_err(|error| BridgeError::Host(format!("file fill failed: {error}")).to_string())?;
        Ok(whole)
    })
}

/// Appends the first `len` bytes of the direct buffer `piece`, one piece a download received, to
/// the stage `stage` names; the module refills the same buffer for the next.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileAppend<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    stage: jlong,
    piece: JByteBuffer<'local>,
    len: jint,
) {
    bridge(&mut env, "file append", &mut |env| {
        let len = usize::try_from(len)
            .map_err(|_| BridgeError::Protocol(format!("{len} is no length")).marker())?;
        let piece = direct_bytes(env, &piece, Some(len)).map_err(|error| error.marker())?;
        file_append(store(handle), stage, piece).map_err(|error| error.marker())
    });
}

/// Appends the `size` bytes at `offset` of `data`, the array React Native's blob module holds a
/// Blob's bytes in, to the stage `stage` names, in pieces of `chunk` bytes, each read once out of
/// the array into one buffer the pieces share.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileImport<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    stage: jlong,
    data: JByteArray<'local>,
    offset: jint,
    size: jint,
    chunk: jint,
) {
    bridge(&mut env, "file import", &mut |env| {
        let imported = (|| -> Result<(), BridgeError> {
            let invalid = |what: &str| BridgeError::Protocol(format!("{what} is out of range"));
            let offset = usize::try_from(offset).map_err(|_| invalid("offset"))?;
            let size = usize::try_from(size).map_err(|_| invalid("size"))?;
            let chunk = usize::try_from(chunk)
                .ok()
                .filter(|chunk| *chunk > 0)
                .ok_or_else(|| invalid("chunk"))?;
            let mut piece: Vec<jbyte> = vec![0; chunk.min(size)];
            let mut at = 0;
            while at < size {
                let len = chunk.min(size - at);
                let start =
                    jni::sys::jsize::try_from(offset + at).map_err(|_| invalid("offset"))?;
                data.get_region(env, start, &mut piece[..len])
                    .map_err(|error| {
                        BridgeError::Protocol(format!("the Blob's bytes are not held: {error}"))
                    })?;
                file_append(store(handle), stage, unsigned(&piece[..len]))?;
                at += len;
            }
            Ok(())
        })();
        imported.map_err(|error| error.marker())
    });
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_close<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    bridge(&mut env, "close", &mut |_| {
        close_handle(store(handle)).map_err(|error| error.to_string())
    });
}

/// Runs a native method's body, turning its error or panic into an `IllegalStateException` and
/// answering the JNI default (null, zero) so nothing unwinds into the JVM.
fn bridge<'local, T: Default>(
    env: &mut EnvUnowned<'local>,
    what: &str,
    body: &mut dyn FnMut(&mut Env<'local>) -> Result<T, String>,
) -> T {
    let outcome = env.with_env_no_catch(|env| -> Result<T, jni::errors::Error> {
        let message = match catch_unwind(AssertUnwindSafe(|| body(env))) {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(message)) => message,
            Err(_) => format!("mobile {what} panicked"),
        };
        throw(env, &message);
        Ok(T::default())
    });
    match outcome.into_outcome() {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => T::default(),
    }
}

fn java_string(
    env: &Env<'_>,
    value: &JString<'_>,
    label: &str,
) -> Result<Option<String>, BridgeError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .try_to_string(env)
        .map(Some)
        .map_err(|error| BridgeError::Protocol(format!("{label} is invalid: {error}")))
}

fn throw(env: &mut Env<'_>, message: &str) {
    env.throw_new(
        JNIString::new("java/lang/IllegalStateException"),
        JNIString::new(message),
    )
    .ok();
}
