//! docs/spec/runtime/icu.yaml, Loaded

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::mem::DropGuard;
use std::ptr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use pack::{Lease, Name, Pack};

use crate::Error;

/// docs/spec/runtime/icu.yaml, Loaded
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
    #[cfg_attr(
        target_os = "android",
        expect(
            clippy::missing_const_for_thread_local,
            reason = "docs/engineering/shape.yaml, Types"
        )
    )]
    static CURRENT: Cell<*const Reader> = const { Cell::new(ptr::null()) };
}

/// docs/spec/runtime/icu.yaml, Loaded
const HEADER: i32 = 24;

/// docs/spec/runtime/icu.yaml, Loaded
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

    /// docs/spec/runtime/icu.yaml, Loaded
    pub(crate) fn with<T>(&self, call: impl FnOnce() -> T) -> Result<T, Error> {
        // docs/spec/runtime/icu.yaml, Loaded
        let current = DropGuard::new(CURRENT.replace(ptr::from_ref(self)), |previous| {
            CURRENT.set(previous);
        });
        let answer = call();
        drop(current);
        match self.failed.borrow_mut().take() {
            Some(failed) => Err(Error::Pack(failed)),
            None => Ok(answer),
        }
    }

    /// docs/spec/runtime/icu.yaml, Loaded
    pub(crate) fn lease(&self, name: &str) -> Result<Lease, Error> {
        let name = Name::decode(name)
            .ok_or_else(|| Error::Pack(pack::Error::Malformed(name.to_owned())))?;
        self.pack.borrow_mut().read(&name).map_err(Error::Pack)
    }

    /// docs/spec/runtime/icu.yaml, Loaded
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

    /// docs/spec/runtime/icu.yaml, Loaded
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
    #[optimize(size)]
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
        // docs/spec/runtime/icu.yaml, Loaded
        if held.open == 0 && !held.leases.is_empty() {
            // SAFETY: docs/spec/runtime/icu.yaml, Loaded
            unsafe { u_cleanup() };
            held.leases.clear();
        }
    }
}

#[cfg_attr(target_family = "wasm", link(wasm_import_module = "icu"))]
unsafe extern "C" {
    fn u_cleanup();
}

/// # Safety
/// docs/spec/runtime/icu.yaml, Called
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
        // SAFETY: docs/spec/runtime/icu.yaml, Loaded
        unsafe { *length = -1 };
        return ptr::null();
    }
    // SAFETY: docs/spec/runtime/icu.yaml, Loaded
    unsafe { (*reader).read(CStr::from_ptr(name), &mut *length) }
}
