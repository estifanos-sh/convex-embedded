//! docs/spec/runtime/host.yaml, Placed

use std::ffi::{CString, c_char, c_int, c_void};
use std::io::Read;

use pack::{Error, Origin};

#[repr(C)]
pub(crate) struct AAssetManager {
    _opaque: [u8; 0],
}

#[repr(C)]
struct AAsset {
    _opaque: [u8; 0],
}

/// docs/spec/runtime/host.yaml, Placed
const STREAMING: c_int = 2;

#[link(name = "android")]
unsafe extern "C" {
    pub(crate) fn AAssetManager_fromJava(
        env: *mut jni::sys::JNIEnv,
        manager: jni::sys::jobject,
    ) -> *mut AAssetManager;
    fn AAssetManager_open(
        manager: *mut AAssetManager,
        name: *const c_char,
        mode: c_int,
    ) -> *mut AAsset;
    fn AAsset_read(asset: *mut AAsset, buf: *mut c_void, count: usize) -> c_int;
    fn AAsset_close(asset: *mut AAsset);
}

/// docs/spec/runtime/host.yaml, Placed
pub(crate) struct Assets {
    manager: *mut AAssetManager,
    dir: String,
}

// SAFETY: docs/spec/runtime/host.yaml, Placed, Lent
unsafe impl Send for Assets {}

impl Assets {
    /// # Safety
    /// docs/spec/runtime/host.yaml, Placed, Lent
    pub(crate) const unsafe fn new(manager: *mut AAssetManager, dir: String) -> Self {
        Self { manager, dir }
    }
}

impl Origin for Assets {
    fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error> {
        let missing = || Error::Incomplete(file.to_owned());
        let name = if self.dir.is_empty() {
            file.to_owned()
        } else {
            format!("{}/{file}", self.dir)
        };
        let name = CString::new(name).map_err(|_| missing())?;
        // SAFETY: docs/spec/runtime/host.yaml, Placed, Lent
        let asset = unsafe { AAssetManager_open(self.manager, name.as_ptr(), STREAMING) };
        if asset.is_null() {
            return Err(missing());
        }
        Ok(Box::new(Asset(asset)))
    }
}

/// docs/spec/runtime/host.yaml, Placed
struct Asset(*mut AAsset);

impl Read for Asset {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // SAFETY: docs/spec/runtime/host.yaml, Placed, Lent
        let read = unsafe { AAsset_read(self.0, buf.as_mut_ptr().cast(), buf.len()) };
        usize::try_from(read).map_err(|_| std::io::Error::other("the asset could not be read"))
    }
}

impl Drop for Asset {
    fn drop(&mut self) {
        // SAFETY: docs/spec/runtime/host.yaml, Placed, Lent
        unsafe { AAsset_close(self.0) };
    }
}
