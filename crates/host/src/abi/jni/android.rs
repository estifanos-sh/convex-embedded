//! React Native Android's platform: the Kotlin `ConvexEmbeddedPlatform` the package attaches
//! (`Native.attach`), which the module's C++ reaches through these functions, and which ends each
//! operation through `Native.settle` or `Native.fetched` from whichever thread finished it. A
//! function that fails writes the failure's UTF-8 text to a non-null `error` and answers `false`,
//! never calling the callback it was handed, whose context is the caller's again; the text is the
//! host's to free with `cem_buffer_free`.

use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{Arc, Mutex},
};

use jni::{
    Env, JavaVM, jni_sig, jni_str,
    objects::{JByteArray, JObject, JObjectArray, JString, JValue},
    refs::Global,
    sys::jlong,
};

#[cfg(feature = "diagnostics")]
use jni::objects::JDoubleArray;

use crate::abi::BridgeResult;
use crate::abi::c::{CemBuffer, CemSlice, items, optional_text, text};

/// One header of a fetch, lent for the call.
#[repr(C)]
pub struct CemHeader {
    pub name: CemSlice,
    pub value: CemSlice,
}

/// A fetch's request, lent for the call; a null `body` sends none.
#[repr(C)]
pub struct CemFetchRequest {
    pub url: CemSlice,
    pub method: CemSlice,
    pub headers: *const CemHeader,
    pub headers_len: usize,
    pub body: CemSlice,
}

/// A fetch's reply, lent for the call.
#[repr(C)]
pub struct CemFetchReply {
    pub status: u32,
    pub status_text: CemSlice,
    pub headers: *const CemHeader,
    pub headers_len: usize,
    pub body: CemSlice,
    pub url: CemSlice,
}

/// Ends an operation: `ok` with its text (null when it answered none) and number, else its
/// failure's text. The text is lent for the call.
pub type CemAndroidSettled = extern "C" fn(*mut c_void, bool, CemSlice, f64);

/// Ends a fetch: its reply, or its failure's text with a null reply. Both are lent for the call.
pub type CemAndroidFetched = extern "C" fn(*mut c_void, CemSlice, *const CemFetchReply);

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

pub(crate) struct Response<'a> {
    pub(crate) status: u32,
    pub(crate) status_text: &'a str,
    pub(crate) headers: &'a [(String, String)],
    pub(crate) body: &'a [u8],
    pub(crate) url: &'a str,
}

pub(crate) fn fetched(token: jlong, answer: Result<Response<'_>, &str>) {
    // SAFETY: the platform hands back each `fetch` token it was given, once.
    let completion = unsafe { completion::<CemAndroidFetched>(token) };
    match answer {
        Ok(response) => {
            let headers: Vec<CemHeader> = response
                .headers
                .iter()
                .map(|(name, value)| CemHeader {
                    name: CemSlice::of(name.as_bytes()),
                    value: CemSlice::of(value.as_bytes()),
                })
                .collect();
            let reply = CemFetchReply {
                status: response.status,
                status_text: CemSlice::of(response.status_text.as_bytes()),
                headers: headers.as_ptr(),
                headers_len: headers.len(),
                body: CemSlice::of(response.body),
                url: CemSlice::of(response.url.as_bytes()),
            };
            (completion.callback)(completion.context, CemSlice::maybe(None), &raw const reply);
        }
        Err(error) => {
            (completion.callback)(
                completion.context,
                CemSlice::of(error.as_bytes()),
                ptr::null(),
            );
        }
    }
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

fn strings<'local>(
    env: &mut Env<'local>,
    values: &mut dyn Iterator<Item = &str>,
    len: usize,
) -> jni::errors::Result<JObjectArray<'local, JString<'local>>> {
    let array = JObjectArray::<JString>::new(env, len, JString::null())?;
    for (index, value) in values.enumerate() {
        let value = env.new_string(value)?;
        array.set_element(env, index, &value)?;
        env.delete_local_ref(value);
    }
    Ok(array)
}

/// Decodes `count` headers C lends at `headers`.
///
/// # Safety
///
/// A non-zero `count` needs `headers` to point to that many headers whose slices are valid.
unsafe fn headers(headers: *const CemHeader, count: usize) -> BridgeResult<Vec<(String, String)>> {
    // SAFETY: the caller's contract above.
    unsafe { items(headers, count) }?
        .iter()
        // SAFETY: as above.
        .map(|header| unsafe { Ok((text(header.name)?, text(header.value)?)) })
        .collect()
}

fn pairs<'local>(
    env: &mut Env<'local>,
    headers: &[(String, String)],
) -> jni::errors::Result<(
    JObjectArray<'local, JString<'local>>,
    JObjectArray<'local, JString<'local>>,
)> {
    let names = strings(
        env,
        &mut headers.iter().map(|(name, _)| name.as_str()),
        headers.len(),
    )?;
    let values = strings(
        env,
        &mut headers.iter().map(|(_, value)| value.as_str()),
        headers.len(),
    )?;
    Ok((names, values))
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

/// The store `handle` opened: the platform makes its files directory and follows the network.
///
/// # Safety
///
/// A non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_opened(handle: u64, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        env.call_method(
            &attached.platform,
            jni_str!("opened"),
            jni_sig!("(J)V"),
            &[JValue::Long(long(handle))],
        )?;
        Ok(())
    })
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

/// Opens the socket `socket` of the store `handle`; `settled` ends it, `ok` once open.
///
/// # Safety
///
/// `url` and the `count` headers at `headers` are lent for the call; `context` is usable by
/// `settled` on any thread; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_socket_open(
    handle: u64,
    socket: u32,
    url: CemSlice,
    headers: *const CemHeader,
    count: usize,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
    let read = || unsafe { Ok((text(url)?, self::headers(headers, count)?)) };
    decoded(error, read, &mut |env, attached, (url, headers)| {
        let url = string(env, url)?;
        let (names, values) = pairs(env, headers)?;
        handed(context, settled, &mut |token| {
            env.call_method(
                &attached.platform,
                jni_str!("socketOpen"),
                jni_sig!("(JILjava/lang/String;[Ljava/lang/String;[Ljava/lang/String;J)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Int(int(socket)),
                    JValue::Object(&url),
                    JValue::Object(&names),
                    JValue::Object(&values),
                    JValue::Long(token),
                ],
            )?;
            Ok(())
        })
    })
}

/// `settled` hears the reason the socket `socket` ended, once it has.
///
/// # Safety
///
/// As `cem_android_socket_open`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_socket_gone(
    handle: u64,
    socket: u32,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    run(error, &mut |env, attached| {
        handed(context, settled, &mut |token| {
            env.call_method(
                &attached.platform,
                jni_str!("socketGone"),
                jni_sig!("(JIJ)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Int(int(socket)),
                    JValue::Long(token),
                ],
            )?;
            Ok(())
        })
    })
}

/// # Safety
///
/// `message` is lent for the call; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_socket_send(
    handle: u64,
    socket: u32,
    message: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
    decoded::<String>(
        error,
        || unsafe { text(message) },
        &mut |env, attached, message| {
            let message = string(env, message)?;
            env.call_method(
                &attached.platform,
                jni_str!("socketSend"),
                jni_sig!("(JILjava/lang/String;)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Int(int(socket)),
                    JValue::Object(&message),
                ],
            )?;
            Ok(())
        },
    )
}

/// # Safety
///
/// `reason` is lent for the call; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_socket_close(
    handle: u64,
    socket: u32,
    code: i32,
    reason: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
    decoded::<String>(
        error,
        || unsafe { text(reason) },
        &mut |env, attached, reason| {
            let reason = string(env, reason)?;
            env.call_method(
                &attached.platform,
                jni_str!("socketClose"),
                jni_sig!("(JIILjava/lang/String;)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Int(int(socket)),
                    JValue::Int(code),
                    JValue::Object(&reason),
                ],
            )?;
            Ok(())
        },
    )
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

/// POSTs the `size` bytes the POST `op` sends to `url`; `settled` answers the response's body and
/// status.
///
/// # Safety
///
/// As `cem_android_export_file`, for `url` and `content_type`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_upload(
    handle: u64,
    url: CemSlice,
    content_type: CemSlice,
    op: u32,
    size: u64,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
    let read = || unsafe { Ok((text(url)?, optional_text(content_type)?)) };
    decoded(error, read, &mut |env, attached, (url, content_type)| {
        let url = string(env, url)?;
        let content_type = maybe(env, content_type.as_deref())?;
        handed(context, settled, &mut |token| {
            env.call_method(
                &attached.platform,
                jni_str!("upload"),
                jni_sig!("(JLjava/lang/String;Ljava/lang/String;IJJ)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Object(&url),
                    JValue::Object(&content_type),
                    JValue::Int(int(op)),
                    JValue::Long(long(size)),
                    JValue::Long(token),
                ],
            )?;
            Ok(())
        })
    })
}

/// GETs `url` into the stage the read `op` fills, in pieces of at most `chunk` bytes; `settled`
/// answers the response's status.
///
/// # Safety
///
/// As `cem_android_export_file`, for `url`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_download(
    handle: u64,
    url: CemSlice,
    op: u32,
    chunk: u32,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
    decoded::<String>(error, || unsafe { text(url) }, &mut |env, attached, url| {
        let url = string(env, url)?;
        handed(context, settled, &mut |token| {
            env.call_method(
                &attached.platform,
                jni_str!("download"),
                jni_sig!("(JLjava/lang/String;IIJ)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Object(&url),
                    JValue::Int(int(op)),
                    JValue::Int(int(chunk)),
                    JValue::Long(token),
                ],
            )?;
            Ok(())
        })
    })
}

/// Cancels the download `op`, which still answers.
///
/// # Safety
///
/// A non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_cancel_download(
    handle: u64,
    op: u32,
    error: *mut CemBuffer,
) -> bool {
    run(error, &mut |env, attached| {
        env.call_method(
            &attached.platform,
            jni_str!("cancelDownload"),
            jni_sig!("(JI)V"),
            &[JValue::Long(long(handle)), JValue::Int(int(op))],
        )?;
        Ok(())
    })
}

/// The core's `advertise` (docs/spec/sync/peers.yaml, Advertised): the local network's DNS-SD
/// announces the 32-byte endpoint `key` at `port` for the store `handle`, and browses.
///
/// # Safety
///
/// `key` is lent for the call; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_advertise(
    handle: u64,
    key: CemSlice,
    port: u32,
    error: *mut CemBuffer,
) -> bool {
    decoded::<&[u8]>(
        error,
        // SAFETY: the caller's contract above.
        || unsafe { items(key.ptr, key.len) },
        &mut |env, attached, key| {
            let key = env.byte_array_from_slice(key)?;
            env.call_method(
                &attached.platform,
                jni_str!("advertise"),
                jni_sig!("(J[BI)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Object(&key),
                    JValue::Int(int(port)),
                ],
            )?;
            Ok(())
        },
    )
}

/// The core's `browse`: the keys of `add` are wanted and those of `drop` no more, 32 bytes each.
///
/// # Safety
///
/// `add` and `drop` are lent for the call; a non-null `error` points to writable `CemBuffer`
/// storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_browse(
    handle: u64,
    add: CemSlice,
    drop: CemSlice,
    error: *mut CemBuffer,
) -> bool {
    decoded::<(&[u8], &[u8])>(
        error,
        // SAFETY: the caller's contract above.
        || unsafe { Ok((items(add.ptr, add.len)?, items(drop.ptr, drop.len)?)) },
        &mut |env, attached, (add, drop)| {
            let add = env.byte_array_from_slice(add)?;
            let drop = env.byte_array_from_slice(drop)?;
            env.call_method(
                &attached.platform,
                jni_str!("browse"),
                jni_sig!("(J[B[B)V"),
                &[
                    JValue::Long(long(handle)),
                    JValue::Object(&add),
                    JValue::Object(&drop),
                ],
            )?;
            Ok(())
        },
    )
}

/// The core's `unlisten`: the advertisement and the browse of the store `handle` end.
///
/// # Safety
///
/// A non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_unadvertise(handle: u64, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        env.call_method(
            &attached.platform,
            jni_str!("unadvertise"),
            jni_sig!("(J)V"),
            &[JValue::Long(long(handle))],
        )?;
        Ok(())
    })
}

/// Reads the secret slot `name` beside the store at `store` (docs/spec/sync/keys.yaml, Slot) on the
/// Kotlin library's Keystore path; `settled` answers its seed as its text, which is wiped once the
/// call returns, a null text for an empty slot, or the failure's text.
///
/// # Safety
///
/// `store`, `name` and `count` are lent for the call; `context` is usable by `settled` on any
/// thread; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_slot_read(
    store: CemSlice,
    name: CemSlice,
    synced: bool,
    count: Option<&u32>,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<(String, String)>(
        error,
        // SAFETY: the caller's contract above.
        || Ok(unsafe { (text(store)?, text(name)?) }),
        &mut |env, attached, (store, name)| {
            let store = string(env, store)?;
            let name = string(env, name)?;
            handed(context, settled, &mut |token| {
                match count {
                    Some(&count) => env.call_method(
                        &attached.platform,
                        jni_str!("slotDevice"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;JJ)V"),
                        &[
                            JValue::Object(&store),
                            JValue::Object(&name),
                            JValue::Long(i64::from(count)),
                            JValue::Long(token),
                        ],
                    )?,
                    None => env.call_method(
                        &attached.platform,
                        jni_str!("slotRead"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;ZJ)V"),
                        &[
                            JValue::Object(&store),
                            JValue::Object(&name),
                            JValue::Bool(synced),
                            JValue::Long(token),
                        ],
                    )?,
                };
                Ok(())
            })
        },
    )
}

/// Writes the seed `secret` to the empty slot `name` beside the store at `store`; `settled` ends
/// it. The Java array the seed is copied into is the platform's to wipe once written.
///
/// # Safety
///
/// As `cem_android_slot_read`, for `secret` too.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_slot_fill(
    store: CemSlice,
    name: CemSlice,
    synced: bool,
    secret: CemSlice,
    count: Option<&u32>,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<(String, String, &[u8])>(
        error,
        // SAFETY: the caller's contract above.
        || Ok(unsafe { (text(store)?, text(name)?, items(secret.ptr, secret.len)?) }),
        &mut |env, attached, (store, name, secret)| {
            let store = string(env, store)?;
            let name = string(env, name)?;
            let secret = env.byte_array_from_slice(secret)?;
            handed(context, settled, &mut |token| {
                match count {
                    Some(&count) => env.call_method(
                        &attached.platform,
                        jni_str!("slotFillDevice"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;[BJJ)V"),
                        &[
                            JValue::Object(&store),
                            JValue::Object(&name),
                            JValue::Object(&secret),
                            JValue::Long(i64::from(count)),
                            JValue::Long(token),
                        ],
                    )?,
                    None => env.call_method(
                        &attached.platform,
                        jni_str!("slotFill"),
                        jni_sig!("(Ljava/lang/String;Ljava/lang/String;Z[BJ)V"),
                        &[
                            JValue::Object(&store),
                            JValue::Object(&name),
                            JValue::Bool(synced),
                            JValue::Object(&secret),
                            JValue::Long(token),
                        ],
                    )?,
                };
                Ok(())
            })
        },
    )
}

/// # Safety
///
/// As `cem_android_slot_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_slot_mark(
    store: CemSlice,
    name: CemSlice,
    count: u32,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<(String, String)>(
        error,
        // SAFETY: the caller's contract above.
        || Ok(unsafe { (text(store)?, text(name)?) }),
        &mut |env, attached, (store, name)| {
            let store = string(env, store)?;
            let name = string(env, name)?;
            handed(context, settled, &mut |token| {
                env.call_method(
                    &attached.platform,
                    jni_str!("slotMark"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;JJ)V"),
                    &[
                        JValue::Object(&store),
                        JValue::Object(&name),
                        JValue::Long(i64::from(count)),
                        JValue::Long(token),
                    ],
                )?;
                Ok(())
            })
        },
    )
}

/// Removes the slot `name` beside the store at `store`; `settled` ends it.
///
/// # Safety
///
/// As `cem_android_slot_read`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_slot_empty(
    store: CemSlice,
    name: CemSlice,
    synced: bool,
    context: *mut c_void,
    settled: CemAndroidSettled,
    error: *mut CemBuffer,
) -> bool {
    decoded::<(String, String)>(
        error,
        // SAFETY: the caller's contract above.
        || Ok(unsafe { (text(store)?, text(name)?) }),
        &mut |env, attached, (store, name)| {
            let store = string(env, store)?;
            let name = string(env, name)?;
            handed(context, settled, &mut |token| {
                env.call_method(
                    &attached.platform,
                    jni_str!("slotEmpty"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;ZJ)V"),
                    &[
                        JValue::Object(&store),
                        JValue::Object(&name),
                        JValue::Bool(synced),
                        JValue::Long(token),
                    ],
                )?;
                Ok(())
            })
        },
    )
}

/// Removes every slot beside the store at `store`, which a reset of that store clears; `settled`
/// ends it.
///
/// # Safety
///
/// As `cem_android_slot_read`.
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

/// Ends the slot read `token` names with `answer`: its seed, none for an empty slot, or its
/// failure's text. The seed is lent to the settle for the call.
pub(crate) fn slotted(token: jlong, answer: Result<Option<&[u8]>, &str>) {
    // SAFETY: the platform hands back each `slotRead` token it was given, once.
    let completion = unsafe { completion::<CemAndroidSettled>(token) };
    let (ok, answer) = match answer {
        Ok(secret) => (true, CemSlice::maybe(secret)),
        Err(failure) => (false, CemSlice::of(failure.as_bytes())),
    };
    (completion.callback)(completion.context, ok, answer, 0.0);
}

/// An action's fetch, redirects not followed; `fetched` answers it.
///
/// # Safety
///
/// `request` points to a request whose slices and headers are lent for the call; `context` is
/// usable by `fetched` on any thread; a non-null `error` points to writable `CemBuffer` storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_fetch(
    request: *const CemFetchRequest,
    context: *mut c_void,
    fetched: CemAndroidFetched,
    error: *mut CemBuffer,
) -> bool {
    let read = || {
        // SAFETY: the caller's contract above.
        let request = unsafe { request.as_ref() }.ok_or_else(absent)?;
        // SAFETY: as above.
        unsafe {
            Ok((
                text(request.method)?,
                text(request.url)?,
                headers(request.headers, request.headers_len)?,
                if request.body.ptr.is_null() {
                    None
                } else {
                    Some(crate::abi::c::bytes(request.body)?)
                },
            ))
        }
    };
    decoded(
        error,
        read,
        &mut |env, attached, (method, url, headers, body)| {
            let method = string(env, method)?;
            let url = string(env, url)?;
            let (names, values) = pairs(env, headers)?;
            let body = body.as_deref().map_or_else(
                || Ok(JObject::null()),
                |body| env.byte_array_from_slice(body).map(JObject::from),
            )?;
            handed(context, fetched, &mut |token| {
                env.call_method(
                &attached.platform,
                jni_str!("fetch"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;[Ljava/lang/String;[BJ)V"),
                &[
                    JValue::Object(&method),
                    JValue::Object(&url),
                    JValue::Object(&names),
                    JValue::Object(&values),
                    JValue::Object(&body),
                    JValue::Long(token),
                ],
            )?;
                Ok(())
            })
        },
    )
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

/// Diagnostics build: while `closed`, no socket hands the replication client a frame.
///
/// # Safety
///
/// A non-null `error` points to writable `CemBuffer` storage.
#[cfg(feature = "diagnostics")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cem_android_hold(closed: bool, error: *mut CemBuffer) -> bool {
    run(error, &mut |env, attached| {
        env.call_method(
            &attached.platform,
            jni_str!("hold"),
            jni_sig!("(Z)V"),
            &[JValue::Bool(closed)],
        )?;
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

/// The texts of a Java `String[]` argument.
pub(crate) fn java_texts(
    env: &mut Env<'_>,
    values: &JObjectArray<'_, JString<'_>>,
) -> jni::errors::Result<Vec<String>> {
    let len = values.len(env)?;
    let mut texts = Vec::with_capacity(len);
    for index in 0..len {
        let value = values.get_element(env, index)?;
        texts.push(value.try_to_string(env)?);
        env.delete_local_ref(value);
    }
    Ok(texts)
}

/// The bytes of a Java `byte[]` argument, empty when null.
pub(crate) fn java_bytes(env: &Env<'_>, value: &JByteArray<'_>) -> jni::errors::Result<Vec<u8>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    env.convert_byte_array(value)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn absent() -> crate::abi::BridgeError {
    crate::abi::BridgeError::Protocol("the request is null".to_owned())
}
