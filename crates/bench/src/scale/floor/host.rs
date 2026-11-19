//! The core reached as Swift and React Native reach it: through `crates/host`'s C ABI, its serial
//! thread and inbox, each turn's effects handed to a performer as the core encoded them. Inputs
//! cross encoded (`cem_give`), frames through `cem_frame` on a reader thread of their own, as a
//! socket's receive thread hands them, so a frame's turn never holds back the bench's reading of
//! the turn before it.
//!
//! A run's wall time is the bench thread's, from the inputs given to the event, less the played
//! deployment's own work; its allocations are the process's, both threads'. A run ends once the
//! core thread has handed nothing for `QUIET`, so one run's last turns never land in the next:
//! the wait is the harness's, never measured.

use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use binding::{CoreAnswer, CoreEffect, CoreInput, Reply};
use host::abi::c::{
    CemBuffer, CemPerformer, CemSlice, cem_buffer_free, cem_close, cem_frame, cem_give,
    cem_open_path,
};

use super::kernel::{Seen, size};
use super::played::Played;
use super::trace::{self, Hop};
use super::{Device, Sample, Until};
use crate::HEAP;

const QUIET: Duration = Duration::from_millis(5);
/// How long a run waits for the core thread before it fails, a hang guard.
const HANG: Duration = Duration::from_secs(120);

/// Copies `buffer` out and frees it, as a platform does.
fn taken(buffer: CemBuffer) -> Vec<u8> {
    let bytes = if buffer.ptr.is_null() {
        Vec::new()
    } else {
        // SAFETY: a buffer the library handed over holds `len` initialized bytes at `ptr` until
        // it is freed, below.
        unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) }.to_vec()
    };
    // SAFETY: the library handed this buffer over, and it is freed once.
    unsafe { cem_buffer_free(buffer) };
    bytes
}

/// Where the performer's turns go: the bench thread's channel.
fn handed(context: *mut c_void, buffer: CemBuffer) {
    sent(context, taken(buffer));
}

fn sent(context: *mut c_void, bytes: Vec<u8>) {
    // SAFETY: `context` is the `Sender` `open` boxed for this store, freed only by `release`,
    // which the library calls last.
    let sender = unsafe { &*context.cast::<Sender<Vec<u8>>>() };
    sender.send(bytes).ok();
}

/// Copies the turn's platform effects out of the slice the library lent for the call, as a
/// platform does.
extern "C" fn performed(context: *mut c_void, effects: CemSlice) {
    trace::handing(Hop::PerformIn, effects.len);
    qos();
    let bytes = if effects.ptr.is_null() {
        Vec::new()
    } else {
        // SAFETY: the library lends `len` initialized bytes at `ptr` for the call.
        unsafe { std::slice::from_raw_parts(effects.ptr, effects.len) }.to_vec()
    };
    sent(context, bytes);
    trace::handed(Hop::PerformOut);
}

extern "C" fn applied(context: *mut c_void, buffer: CemBuffer) {
    trace::handing(Hop::AppIn, buffer.len);
    qos();
    handed(context, buffer);
    trace::handed(Hop::AppOut);
}

/// The `QoS` class each thread ran at, read once: the bench's, then the core's.
static CLASSES: [AtomicU32; 2] = [AtomicU32::new(u32::MAX), AtomicU32::new(u32::MAX)];

fn class() -> u32 {
    let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
    let mut relative = 0;
    // SAFETY: both out pointers are writable, and `pthread_self` names this live thread.
    unsafe {
        libc::pthread_get_qos_class_np(libc::pthread_self(), &raw mut class, &raw mut relative)
    };
    class as u32
}

/// On the core thread: the class it was started at, read once.
fn qos() {
    if CLASSES[1].load(Ordering::Relaxed) == u32::MAX {
        CLASSES[1].store(class(), Ordering::Relaxed);
    }
}

/// The `QoS` class of the bench's thread and of the core's, as `pthread_get_qos_class_np` reads.
pub(super) fn threads() -> String {
    let name = |class: u32| match class {
        0x21 => "user-interactive",
        0x19 => "user-initiated",
        0x15 => "default",
        0x11 => "utility",
        0x09 => "background",
        0x00 => "unspecified",
        _ => "unread",
    };
    format!(
        "\nthread QoS: bench {}, core {}\n",
        name(CLASSES[0].load(Ordering::Relaxed)),
        name(CLASSES[1].load(Ordering::Relaxed))
    )
}

extern "C" fn release(context: *mut c_void) {
    // SAFETY: `context` is the box `open` leaked, released once, last.
    drop(unsafe { Box::from_raw(context.cast::<Sender<Vec<u8>>>()) });
}

extern "C" fn opened(context: *mut c_void, handle: u64, error: CemBuffer) {
    let error = String::from_utf8_lossy(&taken(error)).into_owned();
    // SAFETY: `context` is the box `open` leaked for this open, which settles once.
    let sender = unsafe { Box::from_raw(context.cast::<Sender<Result<u64, String>>>()) };
    sender
        .send(if handle == 0 { Err(error) } else { Ok(handle) })
        .ok();
}

extern "C" fn closed(context: *mut c_void, error: CemBuffer) {
    let error = taken(error);
    // SAFETY: `context` is the box `close` leaked for this close, which settles once.
    let sender = unsafe { Box::from_raw(context.cast::<Sender<Vec<u8>>>()) };
    sender.send(error).ok();
}

pub(super) struct Hosted {
    handle: u64,
    store: PathBuf,
    call: u32,
    turns: Receiver<Vec<u8>>,
    settled: HashMap<u32, CoreAnswer>,
    published: HashMap<u32, Vec<u8>>,
    open: bool,
    /// The socket's reader: a thread of its own handing each frame through `cem_frame`, as a
    /// platform's receive thread does, so the bench's thread reads every turn the core hands it
    /// while a frame's turn runs. `None` once closed.
    reader: Option<Reader>,
}

struct Reader {
    frames: Sender<(u32, String)>,
    reading: std::thread::JoinHandle<Result<(), String>>,
}

impl Reader {
    fn start(handle: u64) -> Self {
        let (frames, queued) = mpsc::channel::<(u32, String)>();
        let reading = std::thread::spawn(move || {
            for (socket, text) in queued {
                frame(handle, socket, &text)?;
            }
            Ok(())
        });
        Self { frames, reading }
    }

    fn stop(self) -> Result<(), String> {
        drop(self.frames);
        self.reading
            .join()
            .unwrap_or_else(|_| Err("the socket's reader panicked".to_owned()))
    }
}

impl Hosted {
    pub(super) fn open(store: &Path) -> Result<(Self, Sample), String> {
        std::fs::create_dir_all(store).map_err(|error| error.to_string())?;
        let path = CString::new(store.join("device.db").to_string_lossy().into_owned())
            .map_err(|error| error.to_string())?;
        let identity = CString::new(super::IDENTITY).map_err(|error| error.to_string())?;
        let (sender, turns) = mpsc::channel::<Vec<u8>>();
        // The library reads the table out and owns it from then on, its `release` included: this
        // copy is never dropped, or it would release the context the library still hands turns.
        let performer = ManuallyDrop::new(CemPerformer {
            context: Box::into_raw(Box::new(sender)).cast(),
            perform: performed,
            app: applied,
            release,
        });
        let (answer, answered) = mpsc::channel::<Result<u64, String>>();
        let before = (HEAP.process(), size(store));
        let started = Instant::now();
        // SAFETY: both strings and the key outlive the call, which copies them, the strings
        // NUL-terminated; the performer's functions take its context on any thread, as `opened`
        // takes its own.
        unsafe {
            cem_open_path(
                path.as_ptr(),
                std::ptr::null(),
                identity.as_ptr(),
                crate::KEY.as_ptr(),
                &raw const *performer,
                Box::into_raw(Box::new(answer)).cast(),
                opened,
            );
        }
        let handle = answered
            .recv_timeout(HANG)
            .map_err(|error| error.to_string())??;
        let spent = started.elapsed();
        let after = HEAP.process();
        let hosted = Self {
            handle,
            store: store.to_owned(),
            call: 0,
            turns,
            settled: HashMap::new(),
            published: HashMap::new(),
            open: true,
            reader: Some(Reader::start(handle)),
        };
        let sample = Sample {
            latency: spent,
            total: spent,
            blocks: after.blocks - before.0.blocks,
            allocated: after.allocated - before.0.allocated,
            written: size(store).saturating_sub(before.1),
            turns: 1,
            ..Sample::default()
        };
        Ok((hosted, sample))
    }

    fn give(&self, inputs: &[CoreInput<'static>]) -> Result<u64, String> {
        let mut out = value::Writer::new();
        for input in inputs {
            input.encode(&mut out);
        }
        let bytes = out.finish();
        trace::mark(Hop::Encoded, u32::try_from(bytes.len()).unwrap_or(u32::MAX));
        let mut error = CemBuffer {
            ptr: std::ptr::null_mut(),
            len: 0,
            capacity: 0,
        };
        // SAFETY: `bytes` holds `len` initialized bytes for the call, and `error` is writable.
        unsafe { cem_give(self.handle, bytes.as_ptr(), bytes.len(), &raw mut error) };
        trace::mark(Hop::Given, 0);
        let error = taken(error);
        if error.is_empty() {
            Ok(bytes.len() as u64)
        } else {
            Err(String::from_utf8_lossy(&error).into_owned())
        }
    }
}

fn frame(handle: u64, socket: u32, text: &str) -> Result<(), String> {
    let empty = || CemBuffer {
        ptr: std::ptr::null_mut(),
        len: 0,
        capacity: 0,
    };
    let (mut reason, mut error) = (empty(), empty());
    trace::mark(Hop::Frame, u32::try_from(text.len()).unwrap_or(u32::MAX));
    // SAFETY: `text` holds `len` initialized bytes for the call; both buffers are writable.
    let reads = unsafe {
        cem_frame(
            handle,
            socket,
            text.as_ptr(),
            text.len(),
            &raw mut reason,
            &raw mut error,
        )
    };
    trace::mark(Hop::Framed, 0);
    let (reason, error) = (taken(reason), taken(error));
    if reads {
        Ok(())
    } else {
        Err(format!(
            "a frame was refused: {}{}",
            String::from_utf8_lossy(&reason),
            String::from_utf8_lossy(&error)
        ))
    }
}

impl Hosted {
    /// Reads one turn's reply, keeping what it settled and published: the sockets and frames it
    /// asks the platform for.
    fn read(&mut self, reply: &[u8], seen: &mut Seen) -> Result<Vec<CoreEffect>, String> {
        let settled = &mut self.settled;
        let published = &mut self.published;
        let mut wire = Vec::new();
        Reply::decode(reply, &mut |input| {
            input.bool()?;
            if input.bool()? {
                input.f64()?;
            }
            while !input.rest().is_empty() {
                match CoreEffect::decode(input)? {
                    CoreEffect::Settle { call, answer } => {
                        seen.settled.push(call);
                        settled.insert(call, answer);
                    }
                    effect @ (CoreEffect::Connect { .. } | CoreEffect::Send { .. }) => {
                        wire.push(effect);
                    }
                    CoreEffect::Publish {
                        subscribers,
                        answer,
                        edits,
                        puts,
                        ..
                    } => {
                        seen.publishes += 1;
                        for watch in subscribers {
                            let value = match (&answer, &edits) {
                                (Some(CoreAnswer::Returned { value }), _) => value.clone(),
                                (None, Some(edits)) => {
                                    let held = published.get(&watch).map_or(&[][..], Vec::as_slice);
                                    crate::scale::edited::apply(
                                        held,
                                        edits,
                                        puts.as_deref().unwrap_or_default(),
                                    )?
                                }
                                _ => continue,
                            };
                            seen.landed.push(watch);
                            published.insert(watch, value);
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        })
        .map_err(|failure| failure.message)?;
        Ok(wire)
    }
}

impl Device for Hosted {
    fn next(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    fn run(
        &mut self,
        played: &mut Played,
        inputs: Vec<CoreInput<'static>>,
        until: &[Until],
    ) -> Result<Sample, String> {
        if inputs
            .iter()
            .any(|input| matches!(input, CoreInput::Close { .. }))
        {
            self.close()?;
            return Ok(Sample::default());
        }
        if CLASSES[0].load(Ordering::Relaxed) == u32::MAX {
            CLASSES[0].store(class(), Ordering::Relaxed);
        }
        let mut seen = Seen::default();
        let mut sample = Sample::default();
        let (heap, written) = (HEAP.process(), size(&self.store));
        let files = storage::FILES.read();
        let started = Instant::now();
        let mut playing = Duration::ZERO;
        sample.into += self.give(&inputs)?;
        let mut latency = None;
        loop {
            let wait = if latency.is_some() { QUIET } else { HANG };
            let reply = match self.turns.recv_timeout(wait) {
                Ok(reply) => reply,
                Err(RecvTimeoutError::Timeout) if latency.is_some() => break,
                Err(error) => return Err(format!("the core thread: {error} before {until:?}")),
            };
            trace::mark(
                Hop::Received,
                u32::try_from(reply.len()).unwrap_or(u32::MAX),
            );
            sample.out += reply.len() as u64;
            sample.turns += 1;
            let wire = self.read(&reply, &mut seen)?;
            trace::mark(Hop::Read, 0);
            if latency.is_none() && seen.holds(until) {
                latency = Some(started.elapsed().saturating_sub(playing));
                trace::mark(Hop::Event, 0);
            }
            let played_at = Instant::now();
            let replies = played.replies(wire)?;
            playing += played_at.elapsed();
            trace::mark(
                Hop::Played,
                u32::try_from(replies.len()).unwrap_or(u32::MAX),
            );
            for reply in replies {
                sample.into += match reply {
                    CoreInput::Frame { socket, text } => {
                        let reader = self.reader.as_ref().ok_or("the store closed")?;
                        let len = text.len() as u64;
                        reader
                            .frames
                            .send((socket, text.into_owned()))
                            .map_err(|_| "the socket's reader ended".to_owned())?;
                        len
                    }
                    reply => self.give(std::slice::from_ref(&reply))?,
                };
            }
        }
        let heap_after = HEAP.process();
        sample.latency = latency.unwrap_or_default();
        sample.total = started
            .elapsed()
            .saturating_sub(playing)
            .saturating_sub(QUIET);
        sample.blocks = heap_after.blocks - heap.blocks;
        sample.allocated = heap_after.allocated - heap.allocated;
        sample.written = size(&self.store).saturating_sub(written);
        sample.files = super::files_since(&files);
        sample.publishes = seen.publishes;
        Ok(sample)
    }

    fn settled(&mut self, call: u32) -> Option<CoreAnswer> {
        self.settled.remove(&call)
    }

    fn published(&self, watch: u32) -> Option<&[u8]> {
        self.published.get(&watch).map(Vec::as_slice)
    }
}

impl Hosted {
    fn close(&mut self) -> Result<(), String> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        if let Some(reader) = self.reader.take() {
            reader.stop()?;
        }
        let (answer, answered) = mpsc::channel::<Vec<u8>>();
        // SAFETY: `closed` takes its context, the box leaked here, once on any thread.
        unsafe { cem_close(self.handle, Box::into_raw(Box::new(answer)).cast(), closed) };
        let error = answered
            .recv_timeout(HANG)
            .map_err(|error| error.to_string())?;
        if error.is_empty() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&error).into_owned())
        }
    }
}

impl Drop for Hosted {
    fn drop(&mut self) {
        self.close().ok();
    }
}
