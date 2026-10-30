//! Where the core's time goes: `SIGPROF` every 250 µs of the process's CPU time, each sample the
//! interrupted thread's program counter and the return addresses of its frame-pointer chain,
//! under the operation the harness named. A sample counts only inside the core (a frame of the
//! kernel or the host crate) or the host's decode of a published answer: the played deployment
//! and the harness's own bookkeeping are not the core's. Apple's arm64 ABI keeps a frame
//! record in every frame, Rust's and QuickJS's C alike, so the chain is the call stack. Symbols
//! come from `dladdr`, so the bench is built with them kept (`CARGO_PROFILE_RELEASE_STRIP=none`);
//! without them every sample reads `unknown`.
//!
//! A sample's leaf is where the time was spent: QuickJS (the interpreter's C), ICU, the system
//! (allocator, copies, file IO), or a Rust crate. Its activity is the outermost frame of the core
//! that names one: a handler's run, a watch's rerun, replication, the turn's effects.

use std::collections::BTreeMap;
use std::ffi::{c_int, c_void, CStr};
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// Words a sample takes: its label, its depth, then its frames.
const SLOT: usize = 64;
const SAMPLES: usize = 1 << 16;
const INTERVAL_US: i64 = 250;

static BUFFER: AtomicPtr<usize> = AtomicPtr::new(std::ptr::null_mut());
static NEXT: AtomicUsize = AtomicUsize::new(0);
static LABEL: AtomicUsize = AtomicUsize::new(0);

/// `ucontext_t.uc_mcontext` on Darwin, and `__ss.__fp` and `__ss.__pc` in the arm64 machine
/// context it points to (`<mach/arm/_structs.h>`): the exception state's 16 bytes, then 29
/// general registers, `fp`, `lr`, `sp` and `pc`.
const MCONTEXT: usize = 48;
const FP: usize = 16 + 29 * 8;
const PC: usize = FP + 3 * 8;

extern "C" fn sampled(_: c_int, _: *mut libc::siginfo_t, context: *mut c_void) {
    let buffer = BUFFER.load(Ordering::Relaxed);
    if buffer.is_null() || context.is_null() {
        return;
    }
    // SAFETY: both read the interrupted thread's own `pthread` record, which lives as long as the
    // thread; neither locks or allocates.
    let (high, size) = unsafe {
        let thread = libc::pthread_self();
        (
            libc::pthread_get_stackaddr_np(thread) as usize,
            libc::pthread_get_stacksize_np(thread),
        )
    };
    let low = high.saturating_sub(size);
    let slot = NEXT.fetch_add(1, Ordering::Relaxed);
    if slot >= SAMPLES {
        return;
    }
    // SAFETY: the kernel hands a `SA_SIGINFO` handler the interrupted thread's `ucontext_t`,
    // whose machine context pointer sits at `MCONTEXT` and holds the thread's registers.
    let (mut fp, pc) = unsafe {
        let machine = context.byte_add(MCONTEXT).cast::<*const c_void>().read();
        (
            machine.byte_add(FP).cast::<usize>().read(),
            machine.byte_add(PC).cast::<usize>().read(),
        )
    };
    // SAFETY: `slot` is below `SAMPLES`, so its `SLOT` words lie inside the buffer `start`
    // allocated, which no one frees while sampling.
    let out = unsafe { buffer.add(slot * SLOT) };
    let mut depth = 0;
    let mut push = |word: usize| {
        if depth + 2 < SLOT {
            // SAFETY: `depth + 2` is within the slot.
            unsafe { out.add(depth + 2).write(word) };
            depth += 1;
        }
    };
    push(pc);
    while fp >= low && fp + 16 <= high && fp % 8 == 0 {
        // SAFETY: `fp` lies inside this thread's stack, where its frame record is two words: the
        // caller's frame pointer and the return address.
        let (next, ret) = unsafe {
            (
                (fp as *const usize).read(),
                (fp as *const usize).add(1).read(),
            )
        };
        if ret == 0 {
            break;
        }
        push(ret & 0x0000_ffff_ffff_ffff);
        if next <= fp {
            break;
        }
        fp = next;
    }
    // SAFETY: the slot's first two words, as above.
    unsafe {
        out.write(LABEL.load(Ordering::Relaxed));
        out.add(1).write(depth);
    }
}

/// The sampler, armed from `start` until it is read.
pub(super) struct Profile {
    buffer: Vec<usize>,
}

impl Profile {
    pub(super) fn start() -> Self {
        let mut buffer = vec![0usize; SAMPLES * SLOT];
        // SAFETY: plain libc calls; the handler is installed before the timer that raises its
        // signal.
        unsafe {
            NEXT.store(0, Ordering::Relaxed);
            BUFFER.store(buffer.as_mut_ptr(), Ordering::Relaxed);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = sampled as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(libc::SIGPROF, &raw const action, std::ptr::null_mut());
            let interval = libc::timeval {
                tv_sec: 0,
                tv_usec: INTERVAL_US.try_into().unwrap_or(250),
            };
            let timer = libc::itimerval {
                it_interval: interval,
                it_value: interval,
            };
            libc::setitimer(libc::ITIMER_PROF, &raw const timer, std::ptr::null_mut());
        }
        Self { buffer }
    }

    /// Names the operation the samples from now on are taken under; 0 takes none.
    pub(super) fn label(label: usize) {
        LABEL.store(label, Ordering::Relaxed);
    }

    /// Stops sampling and reads every sample taken, by label.
    pub(super) fn read(self) -> Samples {
        // SAFETY: the timer is disarmed before the buffer is let go of; a signal already raised
        // finds the buffer null and returns.
        unsafe {
            let off: libc::itimerval = std::mem::zeroed();
            libc::setitimer(libc::ITIMER_PROF, &raw const off, std::ptr::null_mut());
        }
        BUFFER.store(std::ptr::null_mut(), Ordering::Relaxed);
        let taken = NEXT.load(Ordering::Relaxed).min(SAMPLES);
        let mut symbols = Names::default();
        let mut samples = Samples::default();
        for slot in self.buffer.as_chunks::<SLOT>().0.iter().take(taken) {
            let (label, depth) = (slot[0], slot[1].min(SLOT - 2));
            if label == 0 {
                continue;
            }
            let frames = &slot[2..2 + depth];
            // A return address is one past its call; the call is what the frame was in.
            let named: Vec<Option<(String, bool)>> = frames
                .iter()
                .enumerate()
                .map(|(at, pc)| {
                    symbols
                        .name(if at == 0 { *pc } else { pc - 1 })
                        .map(|(symbol, own)| (symbol.to_owned(), own))
                })
                .collect();
            let inside = named.iter().flatten().any(|(symbol, own)| {
                *own && [KERNEL, HOST, DECODE]
                    .iter()
                    .any(|part| symbol.contains(part))
            });
            if !inside {
                continue;
            }
            let leaf = named.first().map_or("unknown", |name| leaf(name.as_ref()));
            let core = named
                .iter()
                .flatten()
                .any(|(symbol, _)| symbol.contains(KERNEL));
            let activity = named
                .iter()
                .find_map(|name| activity(name.as_ref()))
                .unwrap_or(if core {
                    "core: other"
                } else {
                    "host decode of the page"
                });
            let tally = samples.by.entry(label).or_default();
            tally.samples += 1;
            *tally.leaves.entry(leaf).or_default() += 1;
            *tally.activities.entry(activity).or_default() += 1;
        }
        samples
    }
}

/// Each label's samples: their count, by leaf and by activity.
#[derive(Default)]
pub(super) struct Samples {
    pub(super) by: BTreeMap<usize, Tally>,
}

#[derive(Default)]
pub(super) struct Tally {
    pub(super) samples: u64,
    pub(super) leaves: BTreeMap<&'static str, u64>,
    pub(super) activities: BTreeMap<&'static str, u64>,
}

impl Tally {
    /// Each part's share of the samples in percent, largest first.
    pub(super) fn shares(&self, parts: &BTreeMap<&'static str, u64>) -> Vec<(&'static str, u64)> {
        let mut shares: Vec<(&'static str, u64)> = parts
            .iter()
            .map(|(part, count)| (*part, count * 100 / self.samples.max(1)))
            .collect();
        shares.sort_by_key(|share| std::cmp::Reverse(share.1));
        shares
    }
}

/// Symbol names by address, each looked up once.
#[derive(Default)]
struct Names {
    known: BTreeMap<usize, Option<(String, bool)>>,
}

impl Names {
    /// The symbol `address` lies in and whether it is in this executable.
    fn name(&mut self, address: usize) -> Option<(&str, bool)> {
        self.known
            .entry(address)
            .or_insert_with(|| {
                // SAFETY: `Dl_info` is plain pointers, for which all zeroes is a valid value.
                let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
                // SAFETY: `dladdr` reads the loaded images' tables for any address, answering 0
                // for one in none; `info` is written only when it answers non-zero.
                let found = unsafe { libc::dladdr(address as *const c_void, &raw mut info) };
                if found == 0 || info.dli_sname.is_null() {
                    return None;
                }
                // SAFETY: `dladdr` answered non-zero, so both are NUL-terminated strings of the
                // image that stay loaded.
                let (symbol, file) = unsafe {
                    (
                        CStr::from_ptr(info.dli_sname)
                            .to_string_lossy()
                            .into_owned(),
                        CStr::from_ptr(info.dli_fname)
                            .to_string_lossy()
                            .into_owned(),
                    )
                };
                Some((
                    symbol,
                    !file.starts_with("/usr/lib") && !file.starts_with("/System"),
                ))
            })
            .as_ref()
            .map(|(symbol, own)| (symbol.as_str(), *own))
    }
}

/// Rust's mangled names, legacy (`_ZN`) and v0 (`_R`), with or without Darwin's underscore.
fn mangled(symbol: &str) -> bool {
    ["_ZN", "__ZN", "_R", "__R"]
        .iter()
        .any(|prefix| symbol.starts_with(prefix))
}

/// The kernel crate's mangled path, which the bench's own `floor::kernel` module (`5floor6kernel`)
/// does not match.
const KERNEL: &str = "_6kernel";
/// The host's decode of a published answer, the one sample outside the core a row counts.
const DECODE: &str = "5Value6decode";
/// The host crate's mangled path: its serial thread, inbox and turns.
const HOST: &str = "_20convex_embedded_host";

/// The crates a leaf is told apart by, as a mangled name spells each.
const CRATES: [(&str, &str); 13] = [
    ("20convex_embedded_host", "rust: host crate"),
    ("7storage", "rust: storage"),
    ("3lsm", "rust: lsm"),
    ("6kernel", "rust: kernel"),
    ("7runtime", "rust: runtime (QuickJS bridge)"),
    ("6remote", "rust: remote"),
    ("5value", "rust: value codec"),
    ("7binding", "rust: binding codec"),
    ("8sequence", "rust: sequence"),
    ("10serde_json", "rust: serde_json"),
    ("4core", "rust: core/std"),
    ("5alloc", "rust: core/std"),
    ("3std", "rust: core/std"),
];

/// The system's leaves by what they do: the allocator and its copies, a page mapping the
/// allocator asked for, or one thread waking another, each told by a part of its name.
const SYSTEM: [(&str, &str); 11] = [
    ("semaphore", "system: thread handoff"),
    ("psynch", "system: thread handoff"),
    ("ulock", "system: thread handoff"),
    ("madvise", "system: page mapping"),
    ("mmap", "system: page mapping"),
    ("munmap", "system: page mapping"),
    ("vm_", "system: page mapping"),
    ("malloc", "system: malloc and copies"),
    ("free", "system: malloc and copies"),
    ("xzm", "system: malloc and copies"),
    ("_platform_mem", "system: malloc and copies"),
];

/// The file system calls, by their whole name, each its own part: a part of a name would count
/// `pthread_mutex_lock` (which spells `read`) as file IO.
const FILES: [(&str, &str); 20] = [
    ("getattrlist", "system: file IO: getattrlist"),
    ("open", "system: file IO: open"),
    ("openat", "system: file IO: openat"),
    ("pread", "system: file IO: pread"),
    ("pwrite", "system: file IO: pwrite"),
    ("read", "system: file IO: read"),
    ("write", "system: file IO: write"),
    ("fsync", "system: file IO: fsync"),
    ("fcntl", "system: file IO: fcntl"),
    ("stat", "system: file IO: stat"),
    ("fstat", "system: file IO: fstat"),
    ("fstat64", "system: file IO: fstat64"),
    ("fstatat", "system: file IO: fstatat"),
    ("lstat", "system: file IO: lstat"),
    ("close", "system: file IO: close"),
    ("mkdir", "system: file IO: mkdir"),
    ("unlink", "system: file IO: unlink"),
    ("rename", "system: file IO: rename"),
    ("ftruncate", "system: file IO: ftruncate"),
    ("getcwd", "system: file IO: getcwd"),
];

/// The file system call `symbol` names, without Darwin's underscores, its `$` variant or its
/// `_nocancel` twin.
fn file(symbol: &str) -> Option<&'static str> {
    let name = symbol.trim_start_matches('_');
    let name = name.split('$').next().unwrap_or(name);
    let name = name.strip_suffix("_nocancel").unwrap_or(name);
    FILES
        .iter()
        .find(|(call, _)| *call == name)
        .map(|(_, part)| *part)
}

fn leaf(name: Option<&(String, bool)>) -> &'static str {
    let Some((symbol, own)) = name else {
        return "unknown";
    };
    if !own {
        if let Some(part) = file(symbol) {
            return part;
        }
        return SYSTEM
            .iter()
            .find(|(spelled, _)| symbol.contains(spelled))
            .map_or("system: other", |(_, part)| part);
    }
    if symbol.contains("icu_") {
        return "ICU";
    }
    if !mangled(symbol) {
        return "QuickJS";
    }
    CRATES
        .iter()
        .filter_map(|(spelled, part)| symbol.find(spelled).map(|at| (at, *part)))
        .min_by_key(|(at, _)| *at)
        .map_or("rust: other", |(_, part)| part)
}

/// What the core was doing, by the kernel's module or `Core` method a frame names; the innermost
/// such frame decides.
const ACTIVITIES: [(&str, &str); 27] = [
    ("_6kernel7watches", "watch reruns"),
    ("_6kernel8handlers", "handler runs"),
    ("_6kernel5calls", "handler runs"),
    ("_6kernel8dispatch", "handler runs"),
    ("_6kernel6hosted", "handler runs"),
    ("_6kernel5edits", "handler runs"),
    ("_6kernel5reads", "handler runs"),
    ("_6kernel6client", "replication: frames applied"),
    ("_6kernel11replication", "replication"),
    ("_6kernel6served", "replication"),
    ("_6kernel5scope", "replication"),
    ("_6kernel3fan", "replication"),
    ("_6kernel8identity", "replication"),
    ("_6kernel7journal", "journal and outbox"),
    ("_6kernel6outbox", "journal and outbox"),
    ("_6kernel5setup", "install and setup"),
    ("4Core7install", "install and setup"),
    ("4Core7migrate", "install and setup"),
    ("4Core9installed", "install and setup"),
    ("4Core5carry", "replication"),
    ("4Core8maintain", "store maintenance"),
    ("4Core4open", "store open"),
    ("4Core5serve", "replication"),
    ("4Core5admit", "replication"),
    ("4Core4take", "taking inputs"),
    ("4Core3run", "core: other"),
    (
        "_20convex_embedded_host",
        "host loop (inbox, turns, performer)",
    ),
];

fn activity(name: Option<&(String, bool)>) -> Option<&'static str> {
    let (symbol, own) = name?;
    if !own || !mangled(symbol) {
        return None;
    }
    ACTIVITIES
        .iter()
        .find(|(spelled, _)| symbol.contains(spelled))
        .map(|(_, part)| *part)
}
