//! docs/spec/runtime/host.yaml, Attached

use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{Arc, Mutex},
};

use jni::{
    Env, JavaVM, jni_sig, jni_str,
    objects::{JByteArray, JObject, JString, JValue},
    refs::Global,
    sys::jlong,
};
use zeroize::Zeroize as _;

#[cfg(feature = "diagnostics")]
use jni::objects::JDoubleArray;

use crate::abi::BridgeResult;
use crate::abi::c::{CemBuffer, CemSlice, items, optional_text, text};

/// docs/spec/runtime/host.yaml, Attached
pub type CemAndroidSettled = extern "C" fn(*mut c_void, bool, CemSlice, f64);

pub(crate) struct Attached {
    pub(crate) platform: Global<JObject<'static>>,
    pub(crate) assets: Global<JObject<'static>>,
}

// docs/spec/runtime/host.yaml, Attached
static ATTACHED: Mutex<Option<Arc<Attached>>> = Mutex::new(None);

pub(crate) fn attach(attached: Attached) {
    if let Ok(mut current) = ATTACHED.lock() {
        *current = Some(Arc::new(attached));
    }
}

/// docs/spec/runtime/host.yaml, Attached
struct Completion<F> {
    context: *mut c_void,
    callback: F,
}

// SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
unsafe impl<F> Send for Completion<F> {}

fn token<F>(context: *mut c_void, callback: F) -> jlong {
    let address = Box::into_raw(Box::new(Completion { context, callback })).expose_provenance();
    i64::from_ne_bytes((address as u64).to_ne_bytes())
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
unsafe fn completion<F>(token: jlong) -> Box<Completion<F>> {
    let address = u64::from_ne_bytes(token.to_ne_bytes());
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the token is a pointer of this process, which fits its usize"
    )]
    let pointer = ptr::with_exposed_provenance_mut::<Completion<F>>(address as usize);
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    unsafe { Box::from_raw(pointer) }
}

/// docs/spec/runtime/host.yaml, Attached
fn handed<F>(
    context: *mut c_void,
    callback: F,
    call: &mut dyn FnMut(jlong) -> jni::errors::Result<()>,
) -> jni::errors::Result<()> {
    let held = token(context, callback);
    let result = call(held);
    if result.is_err() {
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        drop(unsafe { completion::<F>(held) });
    }
    result
}

pub(crate) fn settle(token: jlong, ok: bool, text: Option<&str>, number: f64) {
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    let completion = unsafe { completion::<CemAndroidSettled>(token) };
    (completion.callback)(
        completion.context,
        ok,
        CemSlice::maybe(text.map(str::as_bytes)),
        number,
    );
}

type Work<'w> = dyn FnMut(&mut Env<'_>, &Attached) -> jni::errors::Result<()> + 'w;

/// docs/spec/runtime/host.yaml, Attached
fn run(error: *mut CemBuffer, work: &mut Work<'_>) -> bool {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let attached = ATTACHED
            .lock()
            .ok()
            .and_then(|current| current.as_ref().map(Arc::clone))
            .ok_or_else(unattached)?;
        let vm = JavaVM::singleton().map_err(failed)?;
        vm.attach_current_thread(|env| work(env, &attached))
            .map_err(failed)
    }));
    let text = match outcome {
        Ok(Ok(())) => return true,
        Ok(Err(text)) => text,
        Err(_) => panicked(),
    };
    if !error.is_null() {
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        unsafe { error.write(CemBuffer::from_vec(text.into_bytes())) };
    }
    false
}

/// docs/spec/runtime/host.yaml, Attached
fn decoded<T>(
    error: *mut CemBuffer,
    read: impl FnOnce() -> BridgeResult<T>,
    work: &mut dyn FnMut(&mut Env<'_>, &Attached, &T) -> jni::errors::Result<()>,
) -> bool {
    match read() {
        Ok(value) => run(error, &mut |env, attached| work(env, attached, &value)),
        Err(failure) => {
            if !error.is_null() {
                // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
                unsafe { error.write(CemBuffer::from_vec(failure.to_string().into_bytes())) };
            }
            false
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unattached() -> String {
    "ConvexEmbeddedPackage did not run; rebuild the application so autolinking includes it."
        .to_owned()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn panicked() -> String {
    "the Android platform panicked".to_owned()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: jni::errors::Error) -> String {
    match error {
        jni::errors::Error::CaughtJavaException { msg, .. } => msg,
        other => other.to_string(),
    }
}

fn string<'local>(env: &mut Env<'local>, value: &str) -> jni::errors::Result<JString<'local>> {
    env.new_string(value)
}

fn maybe<'local>(
    env: &mut Env<'local>,
    value: Option<&str>,
) -> jni::errors::Result<JObject<'local>> {
    value.map_or_else(
        || Ok(JObject::null()),
        |value| env.new_string(value).map(JObject::from),
    )
}

const fn long(value: u64) -> jlong {
    i64::from_ne_bytes(value.to_ne_bytes())
}

fn int(value: u32) -> i32 {
    i32::from_ne_bytes(value.to_ne_bytes())
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_resolve(
    path: CemSlice,
    out: *mut CemBuffer,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    decoded::<String>(
        error,
        || unsafe { text(path) },
        &mut |env, attached, path| {
            let path = string(env, path)?;
            let resolved = env
                .call_method(
                    &attached.platform,
                    jni_str!("resolve"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&path)],
                )?
                .l()?;
            let resolved = env.cast_local::<JString>(resolved)?.try_to_string(env)?;
            // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
            unsafe { out.write(CemBuffer::from_vec(resolved.into_bytes())) };
            Ok(())
        },
    )
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_assets(out: *mut *mut c_void, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        let manager = assets(env, &attached.assets);
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        unsafe { out.write(manager) };
        Ok(())
    })
}

cfg_select! {
    target_os = "android" => {
        fn assets(env: &Env<'_>, assets: &Global<JObject<'static>>) -> *mut c_void {
            // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
            unsafe { super::assets::AAssetManager_fromJava(env.get_raw(), assets.as_raw()) }.cast()
        }
    }
    _ => {
        const fn assets(_env: &Env<'_>, _assets: &Global<JObject<'static>>) -> *mut c_void {
            ptr::null_mut()
        }
    }
}

/// # Safety
/// docs/spec/storage/cipher.md, Key; docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_key(
    store: CemSlice,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<String>(
        error,
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        || unsafe { text(store) },
        &mut |env, attached, store| {
            let store = string(env, store)?;
            handed(context, settled, &mut |token| {
                env.call_method(
                    &attached.platform,
                    jni_str!("key"),
                    jni_sig!("(Ljava/lang/String;J)V"),
                    &[JValue::Object(&store), JValue::Long(token)],
                )?;
                Ok(())
            })
        },
    )
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_opened(
    handle: u64,
    store: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    decoded::<String>(
        error,
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        || unsafe { text(store) },
        &mut |env, attached, store| {
            let store = string(env, store)?;
            env.call_method(
                &attached.platform,
                jni_str!("opened"),
                jni_sig!("(JLjava/lang/String;)V"),
                &[JValue::Long(long(handle)), JValue::Object(&store)],
            )?;
            Ok(())
        },
    )
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Wiped, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_perform(
    handle: u64,
    effects: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    decoded::<&[u8]>(
        error,
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        || unsafe { items(effects.ptr, effects.len) },
        &mut |env, attached, effects| {
            let buffer = super::direct(env, effects)?;
            let performed = env.call_method(
                &attached.platform,
                jni_str!("perform"),
                jni_sig!("(JLjava/nio/ByteBuffer;)V"),
                &[JValue::Long(long(handle)), JValue::Object(&buffer)],
            );
            if !effects.is_empty() {
                let address = env.get_direct_buffer_address(&buffer)?;
                // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
                unsafe { std::slice::from_raw_parts_mut(address, effects.len()) }.zeroize();
            }
            performed?;
            Ok(())
        },
    )
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_closing(handle: u64, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        env.call_method(
            &attached.platform,
            jni_str!("closing"),
            jni_sig!("(J)V"),
            &[JValue::Long(long(handle))],
        )?;
        Ok(())
    })
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_export_file(
    handle: u64,
    op: u32,
    size: u64,
    content_type: CemSlice,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    let read = || unsafe { optional_text(content_type) };
    decoded(error, read, &mut |env, attached, content_type| {
        let content_type = maybe(env, content_type.as_deref())?;
        handed(context, settled, &mut |token| {
            env.call_method(
                &attached.platform,
                jni_str!("exportFile"),
                jni_sig!("(JIJLjava/lang/String;J)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Int(int(op)),
                    JValue::Long(long(size)),
                    JValue::Object(&content_type),
                    JValue::Long(token),
                ],
            )?;
            Ok(())
        })
    })
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_release_file(
    handle: u64,
    url: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    decoded::<String>(error, || unsafe { text(url) }, &mut |env, attached, url| {
        let url = string(env, url)?;
        env.call_method(
            &attached.platform,
            jni_str!("releaseFile"),
            jni_sig!("(JLjava/lang/String;)V"),
            &[JValue::Long(long(handle)), JValue::Object(&url)],
        )?;
        Ok(())
    })
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_import_blob(
    handle: u64,
    blob: CemSlice,
    offset: u64,
    size: u64,
    op: u32,
    chunk: u32,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    decoded::<String>(
        error,
        || unsafe { text(blob) },
        &mut |env, attached, blob| {
            let blob = string(env, blob)?;
            handed(context, settled, &mut |token| {
                env.call_method(
                    &attached.platform,
                    jni_str!("importBlob"),
                    jni_sig!("(JLjava/lang/String;JJIIJ)V"),
                    &[
                        JValue::Long(long(handle)),
                        JValue::Object(&blob),
                        JValue::Long(long(offset)),
                        JValue::Long(long(size)),
                        JValue::Int(int(op)),
                        JValue::Int(int(chunk)),
                        JValue::Long(token),
                    ],
                )?;
                Ok(())
            })
        },
    )
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_export_blob(
    handle: u64,
    op: u32,
    size: u64,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    run(error, &mut |env, attached| {
        handed(context, settled, &mut |token| {
            env.call_method(
                &attached.platform,
                jni_str!("exportBlob"),
                jni_sig!("(JIJJ)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Int(int(op)),
                    JValue::Long(long(size)),
                    JValue::Long(token),
                ],
            )?;
            Ok(())
        })
    })
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_slot_clear(
    store: CemSlice,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<String>(
        error,
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        || Ok(unsafe { text(store)? }),
        &mut |env, attached, store| {
            let store = string(env, store)?;
            handed(context, settled, &mut |token| {
                env.call_method(
                    &attached.platform,
                    jni_str!("slotClear"),
                    jni_sig!("(Ljava/lang/String;J)V"),
                    &[JValue::Object(&store), JValue::Long(token)],
                )?;
                Ok(())
            })
        },
    )
}

/// docs/spec/runtime/host.yaml, Attached, Wiped
pub(crate) fn slotted(token: jlong, answer: Result<Option<&[u8]>, &str>) {
    // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
    let completion = unsafe { completion::<CemAndroidSettled>(token) };
    let (ok, answer) = match answer {
        Ok(secret) => (true, CemSlice::maybe(secret)),
        Err(failure) => (false, CemSlice::of(failure.as_bytes())),
    };
    (completion.callback)(completion.context, ok, answer, 0.0);
}

/// # Safety
/// docs/spec/runtime/host.yaml, Attached, Lent
#[cfg(feature = "diagnostics")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_memory(out: *mut f64, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        let read = env
            .call_method(
                &attached.platform,
                jni_str!("memory"),
                jni_sig!("()[D"),
                &[],
            )?
            .l()?;
        let read = env.cast_local::<JDoubleArray>(read)?;
        let mut values = [0.0; 2];
        read.get_region(env, 0, &mut values)?;
        // SAFETY: docs/spec/runtime/host.yaml, Attached, Lent
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), out, values.len()) };
        Ok(())
    })
}

/// docs/spec/runtime/host.yaml, Direct
pub(crate) fn java_text(env: &Env<'_>, value: &JString<'_>) -> jni::errors::Result<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    value.try_to_string(env).map(Some)
}

/// docs/spec/runtime/host.yaml, Direct
pub(crate) fn java_bytes(env: &Env<'_>, value: &JByteArray<'_>) -> jni::errors::Result<Vec<u8>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    env.convert_byte_array(value)
}
