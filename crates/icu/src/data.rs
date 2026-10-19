//! ICU's data, read through the host's [`Pack`] at an item's first open.
//!
//! The patched loader (`glue/data.cpp`) calls [`convex_icu_read`] on the thread whose call into
//! ICU needed the item, so every call into ICU runs inside [`Reader::with`], which names the pack
//! that thread reads for the call's length. The bytes a read answers stay resident, process-wide,
//! until the last [`crate::Icu`] closes: ICU's caches keep pointers into them for as long as ICU
//! lives, so only its teardown (`u_cleanup`, `glue/data.cpp`'s `icu_close`) lets them go.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use pack::{Lease, Name, Pack};

use crate::Error;

/// The leases ICU holds pointers into, and how many [`crate::Icu`]s are open.
struct Resident {
    leases: Vec<Lease>,
    open: usize,
}

static RESIDENT: Mutex<Resident> = Mutex::new(Resident {
    leases: Vec::new(),
    open: 0,
});

fn resident() -> MutexGuard<'static, Resident> {
    RESIDENT.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    static CURRENT: Cell<*const Reader> = const { Cell::new(ptr::null()) };
}

/// One [`crate::Icu`]'s pack, and the first read that failed during the call in flight.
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
        let outer = CURRENT.replace(ptr::from_ref(self));
        let answer = call();
        CURRENT.set(outer);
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

    fn read(&self, name: &CStr, length: u32) -> *const c_void {
        let found = name
            .to_str()
            .ok()
            .and_then(Name::decode)
            .ok_or_else(|| pack::Error::Malformed(name.to_string_lossy().into_owned()))
            .and_then(|name| self.pack.borrow_mut().read(&name));
        let lease = match found {
            Ok(lease) if usize::try_from(length).is_ok_and(|length| length == lease.len()) => lease,
            Ok(_) => return self.fail(pack::Error::Malformed(name.to_string_lossy().into_owned())),
            Err(failed) => return self.fail(failed),
        };
        let at = lease.as_ptr().cast::<c_void>();
        resident().leases.push(lease);
        at
    }

    #[cold]
    #[inline(never)]
    fn fail(&self, failed: pack::Error) -> *const c_void {
        self.failed.borrow_mut().get_or_insert(failed);
        ptr::null()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut held = resident();
        held.open -= 1;
        if held.open == 0 {
            // SAFETY: no `Icu` is open, so no thread is inside ICU or holds an object of it; the
            // lock keeps one from opening until ICU's caches are gone, after which nothing points
            // into the leases dropped below.
            unsafe { icu_close() };
            held.leases.clear();
        }
    }
}

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn icu_close();
}

/// The patched loader's read of an item, `length` bytes, by its entry's name.
///
/// # Safety
/// `name` is a NUL-terminated string, and the caller is ICU's loader on a thread inside
/// [`Reader::with`] (any other caller is answered null).
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn convex_icu_read(name: *const c_char, length: u32) -> *const c_void {
    let reader = CURRENT.get();
    if reader.is_null() || name.is_null() {
        return ptr::null();
    }
    // SAFETY: `with` set the pointer to a reader it borrows for as long as the call it runs, on
    // this thread, which is the call that reached this read; `name` is NUL-terminated as stated.
    unsafe { (*reader).read(CStr::from_ptr(name), length) }
}
