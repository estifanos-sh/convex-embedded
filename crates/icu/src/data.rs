//! ICU's data, read through the host's [`Pack`] at an item's first open.
//!
//! The patched loader (`udata.cpp`, `convex-embedded.patch`) calls [`convex_icu_read`] on the thread whose call into
//! ICU needed the item, so every call into ICU runs inside [`Reader::with`], which names the pack
//! that thread reads for the call's length. The bytes a read answers stay resident, process-wide,
//! until the last [`crate::Icu`] closes: ICU's caches keep pointers into them for as long as ICU
//! lives, so only its teardown (`u_cleanup`) lets them go.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use pack::{Lease, Name, Pack};

use crate::Error;

/// The leases ICU holds pointers into, by entry, and how many [`crate::Icu`]s are open.
struct Resident {
    leases: BTreeMap<String, Lease>,
    open: usize,
}

static RESIDENT: Mutex<Resident> = Mutex::new(Resident {
    leases: BTreeMap::new(),
    open: 0,
});

fn resident() -> MutexGuard<'static, Resident> {
    RESIDENT.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    static CURRENT: Cell<*const Reader> = const { Cell::new(ptr::null()) };
}

/// The bytes ICU's loader reads of an item before it checks it (`DataHeader`: its size, the magic,
/// then a `UDataInfo`): an item shorter is malformed, never handed to ICU.
const HEADER: i32 = 24;

/// The reader [`CURRENT`] named before [`Reader::with`] named its own, put back when this drops,
/// so a call that unwinds leaves no pointer to a reader behind.
struct Current(*const Reader);

impl Drop for Current {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

/// One [`crate::Icu`]'s pack, and the first read that failed during the call in flight. Every
/// service holding one declares it last, so the ICU objects it holds close before the last
/// `Reader`'s drop ends ICU.
pub(crate) struct Reader {
    pack: RefCell<Box<dyn Pack>>,
    failed: RefCell<Option<pack::Error>>,
}

impl Reader {
    pub(crate) fn open(pack: Box<dyn Pack>) -> Self {
        resident().open += 1;
        Self {
            pack: RefCell::new(pack),
            failed: RefCell::new(None),
        }
    }

    /// Runs `call`, a call into ICU, with this pack answering the items it opens. A read that
    /// fails fails the call whatever ICU made of it, since ICU would otherwise fall back to a
    /// parent locale's data and answer something Convex's runtime does not.
    pub(crate) fn with<T>(&self, call: impl FnOnce() -> T) -> Result<T, Error> {
        let current = Current(CURRENT.replace(ptr::from_ref(self)));
        let answer = call();
        drop(current);
        match self.failed.borrow_mut().take() {
            Some(failed) => Err(Error::Pack(failed)),
            None => Ok(answer),
        }
    }

    /// The lease of an entry the caller reads itself, outside ICU's loader.
    pub(crate) fn lease(&self, name: &str) -> Result<Lease, Error> {
        let name = Name::decode(name)
            .ok_or_else(|| Error::Pack(pack::Error::Malformed(name.to_owned())))?;
        self.pack.borrow_mut().read(&name).map_err(Error::Pack)
    }

    /// The item ICU opens as `name` (`icudt77l/coll/de.res`), which is the pack's entry
    /// `icu/coll/de.res`: its bytes and, in `length`, theirs to count; null with a length of 0
    /// when the dataset holds no such item, and with -1 when the pack failed.
    fn read(&self, name: &CStr, length: &mut i32) -> *const c_void {
        *length = 0;
        let Some(entry) = name
            .to_str()
            .ok()
            .and_then(|name| name.split_once('/'))
            .and_then(|(_, item)| Name::decode(&format!("icu/{item}")))
        else {
            return ptr::null();
        };
        let (at, size) = match self.item(&entry) {
            Ok(held) => held,
            Err(pack::Error::Absent(_)) => return ptr::null(),
            Err(failed) => return self.fail(failed, length),
        };
        let Some(size) = i32::try_from(size).ok().filter(|size| *size >= HEADER) else {
            return self.fail(pack::Error::Malformed(entry.to_string()), length);
        };
        *length = size;
        at.cast()
    }

    /// The bytes of `entry`, resident from its first open: ICU opens an item again for each
    /// service that needs it, and an item is read once. The lock is held across the read, so two
    /// threads opening one item never both lease it.
    fn item(&self, entry: &Name) -> Result<(*const u8, usize), pack::Error> {
        let mut held = resident();
        if let Some(lease) = held.leases.get(entry.as_str()) {
            return Ok((lease.as_ptr(), lease.len()));
        }
        let lease = self.pack.borrow_mut().read(entry)?;
        let lease = held.leases.entry(entry.to_string()).or_insert(lease);
        Ok((lease.as_ptr(), lease.len()))
    }

    #[cold]
    #[inline(never)]
    fn fail(&self, failed: pack::Error, length: &mut i32) -> *const c_void {
        self.failed.borrow_mut().get_or_insert(failed);
        *length = -1;
        ptr::null()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut held = resident();
        held.open -= 1;
        // With no item read no cache of ICU's points into a lease, so ICU is left as it is: in the
        // browser the first call into ICU instantiates its module, which a close has no need of.
        if held.open == 0 && !held.leases.is_empty() {
            // SAFETY: no `Icu` is open, so no thread is inside ICU or holds an object of it; the
            // lock keeps one from opening until ICU's caches are gone, after which nothing points
            // into the leases dropped below.
            unsafe { u_cleanup() };
            held.leases.clear();
        }
    }
}

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn u_cleanup();
}

/// The patched loader's read of the item ICU opens as `name`, which answers its bytes and in
/// `length` how many of them, or null with `length` 0 for an item the dataset lacks and -1 for a
/// pack that failed.
///
/// # Safety
/// `name` is a NUL-terminated string and `length` a writable `i32`, and the caller is ICU's loader
/// on a thread inside [`Reader::with`] (any other caller is answered null with -1).
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn convex_icu_read(
    name: *const c_char,
    length: *mut i32,
) -> *const c_void {
    if length.is_null() {
        return ptr::null();
    }
    let reader = CURRENT.get();
    if reader.is_null() || name.is_null() {
        // SAFETY: `length` is writable as stated.
        unsafe { *length = -1 };
        return ptr::null();
    }
    // SAFETY: `with` set the pointer to a reader it borrows for as long as the call it runs, on
    // this thread, which is the call that reached this read; `name` is NUL-terminated and `length`
    // writable as stated.
    unsafe { (*reader).read(CStr::from_ptr(name), &mut *length) }
}
