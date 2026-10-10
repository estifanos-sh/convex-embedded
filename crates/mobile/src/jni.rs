#![expect(
    unreachable_pub,
    reason = "Android resolves these exported JNI entry points by their stable symbol names"
)]

use std::panic::{catch_unwind, AssertUnwindSafe};

use jni::{
    errors::JniError,
    jni_sig, jni_str,
    objects::{JByteArray, JByteBuffer, JClass, JString, JValue},
    refs::Reference as _,
    strings::JNIString,
    sys::{jboolean, jdouble, jint, jlong, jobject, jstring},
    Env, EnvUnowned, Outcome,
};

use crate::{
    clock_read, close_handle, delete_path, export_file, file_append, file_chunk, open_path,
    request_bytes, BridgeError,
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
    request: JByteArray<'local>,
) -> jobject {
    bridge(&mut env, "request", &mut |env| {
        let request = env.convert_byte_array(&request).map_err(|error| {
            BridgeError::Protocol(format!("request bytes are invalid: {error}")).to_string()
        })?;
        let response = request_bytes(store(handle), request);
        direct(env, &response)
            .map(JByteBuffer::into_raw)
            .map_err(|error| {
                BridgeError::Host(format!("response allocation failed: {error}")).to_string()
            })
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
            export_file(store(handle), key, path)
        })();
        exported.map_err(|error| error.marker())
    })
}

/// The `index`th chunk of the file content `content` names, as a direct buffer the JVM owns, or
/// null past the last.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileChunk<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    content: jlong,
    index: jint,
) -> jobject {
    bridge(&mut env, "file chunk", &mut |env| {
        let index = u32::try_from(index)
            .map_err(|_| BridgeError::Protocol(format!("{index} is no chunk index")).marker())?;
        match file_chunk(store(handle), content, index).map_err(|error| error.marker())? {
            None => Ok(std::ptr::null_mut()),
            Some(chunk) => direct(env, &chunk)
                .map(JByteBuffer::into_raw)
                .map_err(|error| {
                    BridgeError::Host(format!("chunk allocation failed: {error}")).to_string()
                }),
        }
    })
}

/// Appends one piece a download received to the stage `stage` names.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_mobile_Native_fileAppend<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    stage: jlong,
    piece: JByteArray<'local>,
) {
    bridge(&mut env, "file append", &mut |env| {
        let piece = env.convert_byte_array(&piece).map_err(|error| {
            BridgeError::Protocol(format!("piece bytes are invalid: {error}")).to_string()
        })?;
        file_append(store(handle), stage, piece).map_err(|error| error.marker())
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
