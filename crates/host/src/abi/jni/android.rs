//! React Native Android's platform: the Kotlin `ConvexEmbeddedPlatform` the package attaches
//! (`Native.attach`), which the module's C++ reaches through these functions, and which ends each
//! operation through `Native.settle` or `Native.slotted` from whichever thread finished it. The
//! effects a platform performs reach it whole (`cem_android_perform`) and the Android library
//! performs them, as it does its own store's. A function that fails writes the failure's UTF-8
//! text to a non-null `error` and answers `false`, never calling the callback it was handed, whose
//! context is the caller's again; the text is the host's to free with `cem_buffer_free`.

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

/// Ends an operation: `ok` with its text (null when it answered none) and number, else its
/// failure's text. The text is lent for the call.
pub type CemAndroidSettled = extern "C" fn(*mut c_void, bool, CemSlice, f64);

pub(crate) struct Attached {
    pub(crate) platform: Global<JObject<'static>>,
    pub(crate) assets: Global<JObject<'static>>,
}

// React Native makes its packages again when it reloads, so the latest attach replaces the one
// before; an operation in flight keeps the platform it started on.
static ATTACHED: Mutex<Option<Arc<Attached>>> = Mutex::new(None);

pub(crate) fn attach(attached: Attached) {
    if let Ok(mut current) = ATTACHED.lock() {
        *current = Some(Arc::new(attached));
    }
}

/// A completion the platform holds as a `long` until it ends the operation, exactly once.
struct Completion<F> {
    context: *mut c_void,
    callback: F,
}

// SAFETY: each `cem_android_*` function's contract requires `context` to be usable by its callback
// on any thread.
unsafe impl<F> Send for Completion<F> {}

fn token<F>(context: *mut c_void, callback: F) -> jlong {
    let address = Box::into_raw(Box::new(Completion { context, callback })).expose_provenance();
    i64::from_ne_bytes((address as u64).to_ne_bytes())
}

/// The completion `token` names, taken back once.
///
/// # Safety
///
/// `token` was made by `token::<F>` and is taken back here once.
unsafe fn completion<F>(token: jlong) -> Box<Completion<F>> {
    let address = u64::from_ne_bytes(token.to_ne_bytes());
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the token is a pointer of this process, which fits its usize"
    )]
    let pointer = ptr::with_exposed_provenance_mut::<Completion<F>>(address as usize);
    // SAFETY: the caller's contract above.
    unsafe { Box::from_raw(pointer) }
}

/// Calls `call` with a token for `callback`, taking the token back unrun when the call fails, so a
/// function that answers `false` leaves `context` the caller's and never calls `callback`. The
/// platform holds a token only once its method returns: each hands it on (to a queue, a socket or a
/// settle) as its last step, so a method that throws threw before it held one.
fn handed<F>(
    context: *mut c_void,
    callback: F,
    call: &mut dyn FnMut(jlong) -> jni::errors::Result<()>,
) -> jni::errors::Result<()> {
    let held = token(context, callback);
    let result = call(held);
    if result.is_err() {
        // SAFETY: `held` was made by `token::<F>` above, and the platform, whose method threw, never
        // took it.
        drop(unsafe { completion::<F>(held) });
    }
    result
}

pub(crate) fn settle(token: jlong, ok: bool, text: Option<&str>, number: f64) {
    // SAFETY: the platform hands back each `settle` token it was given, once.
    let completion = unsafe { completion::<CemAndroidSettled>(token) };
    (completion.callback)(
        completion.context,
        ok,
        CemSlice::maybe(text.map(str::as_bytes)),
        number,
    );
}

type Work<'w> = dyn FnMut(&mut Env<'_>, &Attached) -> jni::errors::Result<()> + 'w;

/// Runs `work` against the attached platform on this thread, attached to the VM for the call.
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
        // SAFETY: a non-null `error` points to writable `CemBuffer` storage, by each caller's
        // contract.
        unsafe { error.write(CemBuffer::from_vec(text.into_bytes())) };
    }
    false
}

/// Runs `work` over the C arguments `read` decodes, `false` with the decoding's failure.
fn decoded<T>(
    error: *mut CemBuffer,
    read: impl FnOnce() -> BridgeResult<T>,
    work: &mut dyn FnMut(&mut Env<'_>, &Attached, &T) -> jni::errors::Result<()>,
) -> bool {
    match read() {
        Ok(value) => run(error, &mut |env, attached| work(env, attached, &value)),
        Err(failure) => {
            if !error.is_null() {
                // SAFETY: as in `run`.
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

/// The path `path` names for a database, its directory made, as `out`.
///
/// # Safety
///
/// `path` lends UTF-8 for the call; `out` points to writable `CemBuffer` storage; a non-null
/// `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_resolve(
    path: CemSlice,
    out: *mut CemBuffer,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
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
            // SAFETY: the caller's contract above.
            unsafe { out.write(CemBuffer::from_vec(resolved.into_bytes())) };
            Ok(())
        },
    )
}

/// The application's `AAssetManager`, which the attached platform keeps alive, as `out`.
///
/// # Safety
///
/// `out` points to writable storage; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_assets(out: *mut *mut c_void, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        let manager = assets(env, &attached.assets);
        // SAFETY: the caller's contract above.
        unsafe { out.write(manager) };
        Ok(())
    })
}

cfg_select! {
    target_os = "android" => {
        fn assets(env: &Env<'_>, assets: &Global<JObject<'static>>) -> *mut c_void {
            // SAFETY: `env` is this thread's environment and `assets` a live `AssetManager`, whose
            // native manager lives as long as it does.
            unsafe { super::assets::AAssetManager_fromJava(env.get_raw(), assets.as_raw()) }.cast()
        }
    }
    _ => {
        const fn assets(_env: &Env<'_>, _assets: &Global<JObject<'static>>) -> *mut c_void {
            ptr::null_mut()
        }
    }
}

/// The key of the store at `store`, read from its slot before the store opens, or drawn and filled
/// there (docs/spec/storage/cipher.md, Key); `settled` answers its bytes, else the typed failure
/// record the open rejects with.
///
/// # Safety
///
/// `store` is lent for the call; `context` is usable by `settled` on any thread; a non-null
/// `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_key(
    store: CemSlice,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<String>(
        error,
        // SAFETY: the caller's contract above.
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

/// The store `handle` opened at `store`: the platform makes its files directory, follows the
/// network, and starts the Android library's performer of its effects.
///
/// # Safety
///
/// `store` is lent for the call; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_opened(
    handle: u64,
    store: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    decoded::<String>(
        error,
        // SAFETY: the caller's contract above.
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

/// Hands the platform the effects of a turn of the store `handle` that it performs itself
/// (`CemPerformer::perform`), in a direct buffer the JVM owns, wiped once the platform copied
/// them out (docs/spec/sync/keys.yaml, Slot).
///
/// # Safety
///
/// `effects` is lent for the call; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_perform(
    handle: u64,
    effects: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    decoded::<&[u8]>(
        error,
        // SAFETY: the caller's contract above.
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
                // SAFETY: `direct` answered a buffer of exactly `effects.len()` bytes at
                // `address`, which the platform read within the call it returned from.
                unsafe { std::slice::from_raw_parts_mut(address, effects.len()) }.zeroize();
            }
            performed?;
            Ok(())
        },
    )
}

/// The store `handle` closes: its downloads, sockets and files go.
///
/// # Safety
///
/// A non-null `error` points to writable `CemBuffer` storage.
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

/// Writes the `size` bytes the transfer `op` reads to a file of the store's; `settled` answers its
/// `file://` URL, or no text when the store no longer holds them all.
///
/// # Safety
///
/// `content_type` is lent for the call, null when absent; `context` is usable by `settled` on any
/// thread; a non-null `error` points to writable `CemBuffer` storage.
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
    // SAFETY: the caller's contract above.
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
///
/// `url` is lent for the call; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_release_file(
    handle: u64,
    url: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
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

/// Appends the `size` bytes at `offset` of React Native's blob `blob` to the stage the transfer
/// `op` fills, in pieces of `chunk` bytes; `settled` ends it.
///
/// # Safety
///
/// As `cem_android_export_file`, for `blob`.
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
    // SAFETY: the caller's contract above.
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

/// Reads the `size` bytes the transfer `op` reads into a React Native blob; `settled` answers its
/// id and size, a refusal's text with size -1, or no text when the store no longer holds them.
///
/// # Safety
///
/// `context` is usable by `settled` on any thread; a non-null `error` points to writable
/// `CemBuffer` storage.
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

/// Removes every slot beside the store at `store`, which a reset of that store clears; `settled`
/// ends it.
///
/// # Safety
///
/// As `cem_android_key`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_slot_clear(
    store: CemSlice,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<String>(
        error,
        // SAFETY: the caller's contract above.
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

/// Ends the key read `token` names with `answer`: the key, or its failure's text. The key is lent
/// to the settle for the call.
pub(crate) fn slotted(token: jlong, answer: Result<Option<&[u8]>, &str>) {
    // SAFETY: the platform hands back each `key` token it was given, once.
    let completion = unsafe { completion::<CemAndroidSettled>(token) };
    let (ok, answer) = match answer {
        Ok(secret) => (true, CemSlice::maybe(secret)),
        Err(failure) => (false, CemSlice::of(failure.as_bytes())),
    };
    (completion.callback)(completion.context, ok, answer, 0.0);
}

/// The process's resident and peak resident bytes, as `out[0]` and `out[1]`.
///
/// # Safety
///
/// `out` points to two writable `f64`; a non-null `error` points to writable `CemBuffer` storage.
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
        // SAFETY: the caller's contract above.
        unsafe { ptr::copy_nonoverlapping(values.as_ptr(), out, values.len()) };
        Ok(())
    })
}

/// The text of a Java string argument, `None` when null.
pub(crate) fn java_text(env: &Env<'_>, value: &JString<'_>) -> jni::errors::Result<Option<String>> {
    if value.is_null() {
        return Ok(None);
    }
    value.try_to_string(env).map(Some)
}

/// The bytes of a Java `byte[]` argument, empty when null.
pub(crate) fn java_bytes(env: &Env<'_>, value: &JByteArray<'_>) -> jni::errors::Result<Vec<u8>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    env.convert_byte_array(value)
}
