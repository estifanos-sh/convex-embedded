mod android;
#[cfg(target_os = "android")]
mod assets;
mod hold;

use std::panic::{AssertUnwindSafe, catch_unwind};

use jni::{
    AttachConfig, DEFAULT_LOCAL_FRAME_CAPACITY, Env, EnvUnowned, JavaVM, Outcome,
    errors::JniError,
    jni_sig, jni_str,
    objects::{JByteArray, JByteBuffer, JClass, JObject, JString, JValue},
    refs::Reference as _,
    strings::{JNIStr, JNIString},
    sys::{jboolean, jbyte, jint, jlong, jobject, jstring},
};

use binding::{Failure, Reply};
use zeroize::Zeroize as _;

pub use android::*;
#[cfg(target_os = "android")]
pub(crate) use assets::Assets;
pub use hold::*;

use super::{BridgeError, dial, json_read, open};
use crate::{Answer, Host, Once, Performer, Settled, Turn};

/// docs/spec/runtime/host.yaml, Shim
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_admit<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    bridge: JString<'local>,
    wire: JString<'local>,
    storage: JString<'local>,
) {
    self::bridge(&mut env, "admit", &mut |env| {
        let read = |value: &JString<'_>, label: &str| {
            java_string(env, value, label)?
                .ok_or_else(|| BridgeError::Protocol(format!("{label} must not be null")))
        };
        let read = (|| {
            Ok::<_, BridgeError>((
                read(&bridge, "bridge")?,
                read(&wire, "wire")?,
                read(&storage, "storage")?,
            ))
        })()
        .map_err(|error| error.marker())?;
        super::admit(&read.0, &read.1, &read.2).map_err(|failure| failure.bridge())
    });
}

/// docs/spec/storage/cipher.md, Key; docs/spec/runtime/host.yaml, Opened
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_storeSlot<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
) -> jstring {
    bridge(&mut env, "storeSlot", &mut |env| {
        let path = java_string(env, &path, "path")
            .map_err(|failure| failure.marker())?
            .unwrap_or_default();
        env.new_string(kernel::store_slot(&path))
            .map(JString::into_raw)
            .map_err(|error| host_error(format!("text allocation failed: {error}")).marker())
    })
}

/// docs/spec/sync/driver.yaml, Early; docs/spec/runtime/host.yaml, Shim
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_dial<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    deployment: JString<'local>,
    header: JString<'local>,
) -> jstring {
    bridge(&mut env, "dial", &mut |env| {
        let dialed = match (
            java_string(env, &deployment, "deployment"),
            java_string(env, &header, "header"),
        ) {
            (Ok(Some(deployment)), Ok(Some(header))) => dial(&deployment, header),
            _ => None,
        };
        dialed.map_or(Ok(std::ptr::null_mut()), |dialed| {
            env.new_string(dialed)
                .map(JString::into_raw)
                .map_err(|error| host_error(format!("text allocation failed: {error}")).marker())
        })
    })
}

/// docs/spec/runtime/host.yaml, Shim
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_jsonRead<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    text: JString<'local>,
) -> jobject {
    bridge(&mut env, "JSON read", &mut |env| {
        let text = java_string(env, &text, "text")
            .and_then(|text| {
                text.ok_or_else(|| BridgeError::Protocol("text must not be null".to_owned()))
            })
            .and_then(|text| json_read(&text))
            .map_err(|error| error.marker())?;
        env.byte_array_from_slice(&text)
            .map(JByteArray::into_raw)
            .map_err(|error| host_error(format!("value allocation failed: {error}")).marker())
    })
}

/// docs/spec/runtime/host.yaml, Named
const fn store(handle: jlong) -> u64 {
    u64::from_ne_bytes(handle.to_ne_bytes())
}

const fn java_handle(handle: u64) -> jlong {
    i64::from_ne_bytes(handle.to_ne_bytes())
}

/// docs/spec/runtime/host.yaml, Direct
struct Kotlin {
    vm: jni::JavaVM,
    target: jni::refs::Global<JObject<'static>>,
}

impl Kotlin {
    fn deliver(&self, reply: &[u8]) -> Result<(), Failure> {
        attach(&self.vm, HOST, |env| -> jni::errors::Result<()> {
            let buffer = direct(env, reply)?;
            env.call_method(
                &self.target,
                jni_str!("perform"),
                jni_sig!("(Ljava/nio/ByteBuffer;)V"),
                &[JValue::Object(&buffer)],
            )?;
            Ok(())
        })
        .map_err(|error| undelivered(&error))
    }
}

impl Performer for Kotlin {
    /// docs/spec/runtime/host.yaml, Wiped
    fn perform(&mut self, turn: Turn) -> Result<(), Failure> {
        let sealed = turn.sealed();
        let Some(mut reply) = turn.reply() else {
            return Ok(());
        };
        let delivered = self.deliver(&reply);
        if sealed {
            reply.zeroize();
        }
        delivered
    }

    /// docs/spec/runtime/host.yaml, Performed, Direct
    fn failed(&mut self, failure: &Failure) {
        #[expect(
            clippy::unused_result_ok,
            reason = "the failed reply is the last the application is handed: one it cannot take \
                leaves nothing to answer it with"
        )]
        self.deliver(&Reply::failed(failure)).ok();
    }
}

const HOST: &JNIStr = jni_str!("embedded-host");
#[cfg(target_os = "android")]
const MAP: &JNIStr = jni_str!("embedded-map");

fn attach<T>(
    vm: &JavaVM,
    name: &JNIStr,
    callback: impl FnOnce(&mut Env<'_>) -> jni::errors::Result<T>,
) -> jni::errors::Result<T> {
    vm.attach_current_thread_with_config(
        || AttachConfig::new().thread_name(name),
        Some(DEFAULT_LOCAL_FRAME_CAPACITY),
        callback,
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undelivered(error: &jni::errors::Error) -> Failure {
    Failure::coded(
        "EMBEDDED_RUNTIME",
        format!("a turn's effects could not be handed to the application: {error}"),
    )
}

/// docs/spec/runtime/host.yaml, Direct
fn settle_into<T: Send + 'static>(
    env: &Env<'_>,
    target: &JObject<'_>,
    into: fn(T) -> Result<jlong, Failure>,
) -> Result<Settled<T>, BridgeError> {
    let vm = env
        .get_java_vm()
        .map_err(|error| host_error(format!("no JVM: {error}")))?;
    let target = env
        .new_global_ref(target)
        .map_err(|error| host_error(format!("no settle reference: {error}")))?;
    Ok(Once::new(
        Box::new(move |result| {
            let (handle, error) = match result.and_then(into) {
                Ok(handle) => (handle, None),
                Err(failure) => (0, Some(failure.bridge())),
            };
            #[expect(
                clippy::unused_result_ok,
                reason = "the settle call is the only way back to the JVM: one it cannot take \
                    leaves its exception pending there"
            )]
            attach(&vm, HOST, |env| -> jni::errors::Result<()> {
                let error = error.map(|message| env.new_string(message)).transpose()?;
                let none = JObject::null();
                let error = error.as_deref().unwrap_or(&none);
                env.call_method(
                    &target,
                    jni_str!("settled"),
                    jni_sig!("(JLjava/lang/String;)V"),
                    &[JValue::Long(handle), JValue::Object(error)],
                )?;
                Ok(())
            })
            .ok();
        }),
        || {
            Err(Failure::coded(
                "EMBEDDED_STORE_ENDED",
                "the store's host thread has ended",
            ))
        },
    ))
}

/// docs/spec/runtime/host.yaml, Opened, Direct
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_open<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
    selector_key: JString<'local>,
    default_identity_key: JString<'local>,
    key: JByteArray<'local>,
    performer: JObject<'local>,
    settled: JObject<'local>,
) {
    bridge(&mut env, "open", &mut |env| {
        let settle = settle_into(env, &settled, |handle: u64| Ok(java_handle(handle)))
            .map_err(|error| error.marker())?;
        let performer = Kotlin {
            vm: env
                .get_java_vm()
                .map_err(|error| host_error(format!("no JVM: {error}")).marker())?,
            target: env
                .new_global_ref(&performer)
                .map_err(|error| host_error(format!("no performer reference: {error}")).marker())?,
        };
        let parsed = (|| {
            let path = java_string(env, &path, "path")?
                .ok_or_else(|| BridgeError::Protocol("path must not be null".to_owned()))?;
            let selector_key = java_string(env, &selector_key, "selectorKey")?;
            let default_identity_key =
                java_string(env, &default_identity_key, "defaultIdentityKey")?;
            let mut held = [0i8; 32];
            key.get_region(env, 0, &mut held)
                .map_err(|error| BridgeError::Protocol(format!("the store's key: {error}")))?;
            let key = held.map(i8::cast_unsigned);
            held.zeroize();
            Ok::<_, BridgeError>((path, selector_key, default_identity_key, key))
        })();
        match parsed {
            Ok((path, selector_key, default_identity_key, key)) => {
                open(
                    path,
                    selector_key,
                    default_identity_key,
                    key,
                    Box::new(performer),
                    settle,
                );
            }
            Err(error) => settle.send(Err(error.failure())),
        }
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Direct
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
    // SAFETY: docs/spec/runtime/host.yaml, Direct, Lent
    Ok(unsafe { std::slice::from_raw_parts(address, len) })
}

/// docs/spec/runtime/host.yaml, Numbered, Direct
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_post<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    request: JByteBuffer<'local>,
    len: jint,
    settle: JObject<'local>,
) {
    bridge(&mut env, "post", &mut |env| {
        let len = usize::try_from(len)
            .map_err(|_| BridgeError::Protocol(format!("{len} is no length")).marker())?;
        let bytes = direct_bytes(env, &request, Some(len)).map_err(|error| error.marker())?;
        let vm = env
            .get_java_vm()
            .map_err(|error| host_error(format!("no JVM: {error}")).marker())?;
        let settle = env
            .new_global_ref(&settle)
            .map_err(|error| host_error(format!("no settle reference: {error}")).marker())?;
        Host::find(store(handle)).call(
            bytes,
            Answer::new(Box::new(move |reply| {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "the settle call is the only way back to the JVM: one it cannot take \
                        leaves its exception pending there"
                )]
                attach(&vm, HOST, |env| -> jni::errors::Result<()> {
                    let buffer = direct_with(env, reply.len(), &mut |out| reply.write_to(out))?;
                    env.call_method(
                        &settle,
                        jni_str!("settle"),
                        jni_sig!("(Ljava/nio/ByteBuffer;)V"),
                        &[JValue::Object(&buffer)],
                    )?;
                    Ok(())
                })
                .ok();
            })),
        );
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Numbered, Direct
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_give<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    inputs: JByteBuffer<'local>,
    len: jint,
) -> jlong {
    bridge(&mut env, "give", &mut |env| {
        let len = usize::try_from(len)
            .map_err(|_| BridgeError::Protocol(format!("{len} is no length")).marker())?;
        let bytes = direct_bytes(env, &inputs, Some(len)).map_err(|error| error.marker())?;
        Host::find(store(handle))
            .give_encoded(bytes)
            .map(jlong::from)
            .map_err(|failure| failure.bridge())
    })
}

/// docs/spec/runtime/host.yaml, Framed
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_frame<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    socket: jlong,
    message: JString<'local>,
) -> jstring {
    bridge(&mut env, "frame", &mut |env| {
        let message = java_string(env, &message, "message")
            .and_then(|message| {
                message.ok_or_else(|| BridgeError::Protocol("message must not be null".to_owned()))
            })
            .map_err(|error| error.marker())?;
        let socket = u32::try_from(socket).map_err(|_| {
            BridgeError::Protocol("socket must fit an unsigned 32-bit id".to_owned()).marker()
        })?;
        let unread = Host::find(store(handle))
            .frame(socket, message)
            .map_err(|failure| failure.bridge())?;
        unread.map_or(Ok(std::ptr::null_mut()), |unread| {
            env.new_string(unread)
                .map(JString::into_raw)
                .map_err(|error| host_error(format!("text allocation failed: {error}")).marker())
        })
    })
}

/// docs/spec/runtime/host.yaml, Chunked
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_exportFile<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    op: jint,
    size: jlong,
    path: JString<'local>,
) -> jboolean {
    bridge(&mut env, "file export", &mut |env| {
        let op = transfer_op(op).map_err(|error| error.marker())?;
        let size = u64::try_from(size)
            .map_err(|_| BridgeError::Protocol(format!("{size} is no size")).marker())?;
        let path = java_string(env, &path, "path")
            .and_then(|path| {
                path.ok_or_else(|| BridgeError::Protocol("path must not be null".to_owned()))
            })
            .map_err(|error| error.marker())?;
        Host::find(store(handle))
            .export(op, size, &path)
            .map_err(|failure| failure.bridge())
    })
}

/// docs/spec/runtime/host.yaml, Chunked
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_fileImport<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    op: jint,
    data: JByteArray<'local>,
    offset: jint,
    size: jint,
    chunk: jint,
) {
    bridge(&mut env, "file import", &mut |env| {
        let op = transfer_op(op).map_err(|error| error.marker())?;
        let range = |value: jint| usize::try_from(value).ok();
        let held = data
            .len(env)
            .map_err(|error| host_error(error.to_string()).marker())?;
        let (Some(offset), Some(size), Some(chunk)) = (range(offset), range(size), range(chunk))
        else {
            return Err(
                BridgeError::Protocol("the Blob's range is out of range".to_owned()).marker(),
            );
        };
        if chunk == 0 || offset.checked_add(size).is_none_or(|end| end > held) {
            return Err(
                BridgeError::Protocol("the Blob's range is out of range".to_owned()).marker(),
            );
        }
        let mut piece: Vec<jbyte> = vec![0; chunk.min(size)];
        let mut at = 0;
        while at < size {
            let length = chunk.min(size - at);
            let start = jint::try_from(offset + at).map_err(|_| {
                BridgeError::Protocol("the Blob is out of range".to_owned()).marker()
            })?;
            data.get_region(env, start, &mut piece[..length])
                .map_err(|error| host_error(error.to_string()).marker())?;
            Host::find(store(handle))
                .append(op, unsigned(&piece[..length]))
                .map_err(|failure| failure.bridge())?;
            at += length;
        }
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Chunked
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_fileFill<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    op: jint,
    size: jlong,
    target: JByteArray<'local>,
) -> jboolean {
    bridge(&mut env, "file fill", &mut |env| {
        let op = transfer_op(op).map_err(|error| error.marker())?;
        let held = target
            .len(env)
            .map_err(|error| host_error(error.to_string()).marker())?;
        if usize::try_from(size).ok() != Some(held) {
            return Err(
                BridgeError::Protocol("the array cannot hold the file's bytes".to_owned()).marker(),
            );
        }
        let mut out = Vec::new();
        let mut at = 0;
        let mut index = 0;
        while Host::find(store(handle))
            .chunk(op, index, &mut out)
            .map_err(|failure| failure.bridge())?
        {
            let chunk = &out[storage::CHUNK_ROOM..];
            if chunk.len() > held - at {
                return Err(
                    BridgeError::Protocol("the file is longer than its array".to_owned()).marker(),
                );
            }
            let start = jint::try_from(at).map_err(|_| {
                BridgeError::Protocol("the file is out of range".to_owned()).marker()
            })?;
            target
                .set_region(env, start, signed(chunk))
                .map_err(|error| host_error(error.to_string()).marker())?;
            at += chunk.len();
            index += 1;
        }
        Ok(at == held)
    })
}

const fn unsigned(bytes: &[jbyte]) -> &[u8] {
    // SAFETY: docs/spec/runtime/host.yaml, Direct, Lent
    unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
}

const fn signed(bytes: &[u8]) -> &[jbyte] {
    // SAFETY: docs/spec/runtime/host.yaml, Direct, Lent
    unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
}

/// docs/spec/runtime/host.yaml, Direct
fn direct<'local>(env: &mut Env<'local>, bytes: &[u8]) -> jni::errors::Result<JByteBuffer<'local>> {
    direct_with(env, bytes.len(), &mut |out| out.copy_from_slice(bytes))
}

/// docs/spec/runtime/host.yaml, Direct
fn direct_with<'local>(
    env: &mut Env<'local>,
    len: usize,
    fill: &mut dyn FnMut(&mut [u8]),
) -> jni::errors::Result<JByteBuffer<'local>> {
    let size = i32::try_from(len).map_err(|_| jni::errors::Error::JniCall(JniError::NoMemory))?;
    let buffer = env
        .call_static_method(
            jni_str!("java/nio/ByteBuffer"),
            jni_str!("allocateDirect"),
            jni_sig!("(I)Ljava/nio/ByteBuffer;"),
            &[JValue::Int(size)],
        )?
        .l()?;
    let buffer = env.cast_local::<JByteBuffer>(buffer)?;
    if len > 0 {
        let address = env.get_direct_buffer_address(&buffer)?;
        // SAFETY: docs/spec/runtime/host.yaml, Direct, Lent
        fill(unsafe { std::slice::from_raw_parts_mut(address, len) });
    }
    Ok(buffer)
}

/// docs/spec/runtime/host.yaml, Placed, Direct
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_map<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    root: JString<'local>,
    placed: JObject<'local>,
) {
    bridge(&mut env, "map", &mut |env| {
        let settle = placed_into(env, &placed).map_err(|error| error.marker())?;
        match java_string(env, &root, "root").and_then(|root| {
            root.ok_or_else(|| BridgeError::Protocol("root must not be null".to_owned()))
        }) {
            Ok(root) => crate::map(root, settle),
            Err(error) => settle.send(Err(error.failure())),
        }
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Placed, Direct
#[cfg(target_os = "android")]
fn placed_into(env: &Env<'_>, target: &JObject<'_>) -> Result<Settled<crate::Placed>, BridgeError> {
    let vm = env
        .get_java_vm()
        .map_err(|error| host_error(format!("no JVM: {error}")))?;
    let target = env
        .new_global_ref(target)
        .map_err(|error| host_error(format!("no placed reference: {error}")))?;
    Ok(Once::new(
        Box::new(move |result: Result<crate::Placed, Failure>| {
            #[expect(
                clippy::unused_result_ok,
                reason = "docs/spec/runtime/host.yaml, Placed"
            )]
            attach(&vm, MAP, |env| -> jni::errors::Result<()> {
                let (graph, schema, store, error) = match &result {
                    Ok(placed) => (
                        Some(env.new_string(&placed.graph)?),
                        Some(env.new_string(&placed.schema)?),
                        Some(env.byte_array_from_slice(&placed.store)?),
                        None,
                    ),
                    Err(failure) => (None, None, None, Some(env.new_string(failure.bridge())?)),
                };
                let none = JObject::null();
                env.call_method(
                    &target,
                    jni_str!("placed"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;[BLjava/lang/String;)V"),
                    &[
                        JValue::Object(graph.as_deref().unwrap_or(&none)),
                        JValue::Object(schema.as_deref().unwrap_or(&none)),
                        JValue::Object(store.as_deref().unwrap_or(&none)),
                        JValue::Object(error.as_deref().unwrap_or(&none)),
                    ],
                )?;
                Ok(())
            })
            .ok();
        }),
        || {
            Err(Failure::coded(
                "EMBEDDED_STORE_ENDED",
                "the placing thread has ended",
            ))
        },
    ))
}

/// docs/spec/runtime/host.yaml, Chunked, Direct
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_transferChunk<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    op: jint,
    index: jint,
    reuse: JByteBuffer<'local>,
) -> jobject {
    bridge(&mut env, "transfer chunk", &mut |env| {
        let op = transfer_op(op).map_err(|error| error.marker())?;
        let index = u32::try_from(index)
            .map_err(|_| BridgeError::Protocol(format!("{index} is no chunk index")).marker())?;
        let mut out = Vec::new();
        if !Host::find(store(handle))
            .chunk(op, index, &mut out)
            .map_err(|failure| failure.bridge())?
        {
            return Ok(std::ptr::null_mut());
        }
        refill(env, &reuse, &out[storage::CHUNK_ROOM..])
            .map_err(|error| host_error(format!("chunk allocation failed: {error}")).marker())
    })
}

fn transfer_op(op: jint) -> Result<u32, BridgeError> {
    u32::try_from(op).map_err(|_| BridgeError::Protocol(format!("{op} is no operation")))
}

/// docs/spec/runtime/host.yaml, Chunked, Direct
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
    // SAFETY: docs/spec/runtime/host.yaml, Direct, Lent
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

/// docs/spec/runtime/host.yaml, Chunked, Direct
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_transferAppend<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    op: jint,
    piece: JByteBuffer<'local>,
    len: jint,
) {
    bridge(&mut env, "transfer append", &mut |env| {
        let op = transfer_op(op).map_err(|error| error.marker())?;
        let len = usize::try_from(len)
            .map_err(|_| BridgeError::Protocol(format!("{len} is no length")).marker())?;
        let piece = direct_bytes(env, &piece, Some(len)).map_err(|error| error.marker())?;
        Host::find(store(handle))
            .append(op, piece)
            .map_err(|failure| failure.bridge())
    });
}

/// docs/spec/runtime/host.yaml, Closed, Direct
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_host_Native_close<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
    settled: JObject<'local>,
) {
    bridge(&mut env, "close", &mut |env| {
        let settle = settle_into(env, &settled, |(): ()| Ok(0)).map_err(|error| error.marker())?;
        Host::find(store(handle)).close(settle);
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Attached
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_attach<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    platform: JObject<'local>,
    assets: JObject<'local>,
) {
    bridge(&mut env, "attach", &mut |env| {
        let held = |value: &JObject<'_>, label: &str| {
            env.new_global_ref(value)
                .map_err(|error| host_error(format!("no {label} reference: {error}")).marker())
        };
        android::attach(android::Attached {
            platform: held(&platform, "platform")?,
            assets: held(&assets, "assets")?,
        });
        Ok(())
    });
}

/// docs/spec/runtime/native.yaml, Failure; docs/spec/runtime/calls.yaml, Coded
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_failure<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    code: JString<'local>,
    message: JString<'local>,
) -> jstring {
    bridge(&mut env, "failure", &mut |env| {
        let code = android::java_text(env, &code)
            .map_err(|error| host_error(format!("the code is invalid: {error}")).marker())?;
        let message = android::java_text(env, &message)
            .map_err(|error| host_error(format!("the message is invalid: {error}")).marker())?;
        let failure = match (code.as_deref(), message.as_deref()) {
            (Some(code), Some(message)) => binding::Failure::coded(code, message),
            (_, Some(message)) => binding::Failure::coded("EMBEDDED_RUNTIME", message),
            _ => binding::Failure::coded("EMBEDDED_RUNTIME", "the failure carried no message"),
        };
        Ok(env
            .new_string(failure.bridge())
            .map_err(|error| host_error(format!("the failure text: {error}")).marker())?
            .into_raw())
    })
}

/// docs/spec/runtime/host.yaml, Attached
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_settle<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    token: jlong,
    ok: jboolean,
    text: JString<'local>,
    number: f64,
) {
    bridge(&mut env, "settle", &mut |env| {
        let text = android::java_text(env, &text)
            .map_err(|error| host_error(format!("the text is invalid: {error}")).marker())?;
        android::settle(token, ok, text.as_deref(), number);
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Attached, Wiped
#[unsafe(no_mangle)]
pub extern "system" fn Java_sh_estifanos_convex_embedded_rn_Native_slotted<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    token: jlong,
    error: JString<'local>,
    secret: JByteArray<'local>,
) {
    bridge(&mut env, "slotted", &mut |env| {
        let read = |env: &mut Env<'local>| -> jni::errors::Result<_> {
            let failure = android::java_text(env, &error)?;
            let secret = if secret.is_null() {
                None
            } else {
                Some(android::java_bytes(env, &secret)?)
            };
            Ok((failure, secret))
        };
        match read(env) {
            Ok((Some(failure), mut secret)) => {
                if let Some(secret) = &mut secret {
                    secret.zeroize();
                }
                android::slotted(token, Err(&failure));
            }
            Ok((None, mut secret)) => {
                android::slotted(token, Ok(secret.as_deref()));
                if let Some(secret) = &mut secret {
                    secret.zeroize();
                }
            }
            Err(error) => {
                let text = format!("the slot's answer is invalid: {error}");
                android::slotted(token, Err(&text));
            }
        }
        Ok(())
    });
}

/// docs/spec/runtime/host.yaml, Thrown
fn bridge<'local, T: Default>(
    env: &mut EnvUnowned<'local>,
    what: &str,
    body: &mut dyn FnMut(&mut Env<'local>) -> Result<T, String>,
) -> T {
    let outcome = env.with_env_no_catch(|env| -> Result<T, jni::errors::Error> {
        let message = match catch_unwind(AssertUnwindSafe(|| body(env))) {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(message)) => message,
            Err(_) => {
                Failure::coded("EMBEDDED_INVARIANT", format!("the JNI {what} panicked")).bridge()
            }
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

/// docs/spec/runtime/host.yaml, Thrown
fn throw(env: &mut Env<'_>, message: &str) {
    if env.exception_check() {
        return;
    }
    #[expect(
        clippy::unused_result_ok,
        reason = "a throw that fails leaves the JVM's own pending exception, which the caller sees"
    )]
    env.throw_new(
        JNIString::new("java/lang/IllegalStateException"),
        JNIString::new(message),
    )
    .ok();
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn host_error(message: String) -> BridgeError {
    BridgeError::Encoded(Failure::coded("EMBEDDED_STORAGE", message))
}

#[cfg(feature = "diagnostics")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_convex_embedded_bench_Tally_read<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jobject {
    bridge(&mut env, "tally", &mut |env| {
        let read = crate::tally::read().map(|count| i64::try_from(count).unwrap_or(i64::MAX));
        let array = env
            .new_long_array(read.len())
            .map_err(|error| host_error(format!("tally allocation failed: {error}")).marker())?;
        array
            .set_region(env, 0, &read)
            .map_err(|error| host_error(format!("tally write failed: {error}")).marker())?;
        Ok(array.into_raw())
    })
}
