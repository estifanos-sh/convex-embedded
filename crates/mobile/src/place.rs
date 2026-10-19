//! Where a mobile build put an application's pack, read once by `host::place`: an application
//! bundle's directory, an Android package's assets, and the files a JavaScript bundle carries in
//! front of either.

use std::io::Read;

use pack::{Error, Origin};

/// Where one file of a pack is, when the caller names it.
pub(crate) enum Carry {
    /// Its bytes, which a JavaScript bundle carried.
    Bytes(Vec<u8>),
    /// Another name in the directory the native build put the rest in (Convex's ICU data, which a
    /// package ships as `icu.dat`).
    Named(String),
}

/// The files the caller names (the manifest and the application's own sections a JavaScript
/// bundle carries), in front of the directory the native build put the rest in.
pub(crate) struct Carried {
    pub(crate) files: Vec<(String, Carry)>,
    pub(crate) rest: Box<dyn Origin + Send>,
}

impl Origin for Carried {
    fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error> {
        match self.files.iter().find(|(name, _)| name == file) {
            Some((_, Carry::Bytes(bytes))) => Ok(Box::new(bytes.as_slice())),
            Some((_, Carry::Named(named))) => self.rest.open(named),
            None => self.rest.open(file),
        }
    }
}

#[cfg(target_os = "android")]
pub(crate) use android::{AAssetManager_fromJava, Assets};

#[cfg(target_os = "android")]
mod android {
    use std::ffi::{c_char, c_int, c_void, CString};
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

    /// `AASSET_MODE_STREAMING`: read in order, once, which a compressed asset allows.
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

    /// The assets of an Android package under the directory `dir` (the root when empty), read
    /// through the NDK's asset manager, so an asset the build compressed streams like any other.
    pub(crate) struct Assets {
        manager: *mut AAssetManager,
        dir: String,
        /// The Java `AssetManager` the native one belongs to, kept alive while this reads, when
        /// the caller holds no reference of its own.
        _held: Option<jni::refs::Global<jni::objects::JObject<'static>>>,
    }

    // SAFETY: the NDK's asset manager may be used from any thread, and each asset this opens is
    // read and closed by the one thread that opened it.
    unsafe impl Send for Assets {}

    impl Assets {
        /// # Safety
        /// `manager` is a valid asset manager that outlives this value, or that `held` keeps alive.
        pub(crate) const unsafe fn new(
            manager: *mut AAssetManager,
            dir: String,
            held: Option<jni::refs::Global<jni::objects::JObject<'static>>>,
        ) -> Self {
            Self {
                manager,
                dir,
                _held: held,
            }
        }
    }

    impl Origin for Assets {
        fn open(&self, file: &str) -> Result<Box<dyn Read + '_>, Error> {
            let missing = || Error::Missing(file.to_owned());
            let name = if self.dir.is_empty() {
                file.to_owned()
            } else {
                format!("{}/{file}", self.dir)
            };
            let name = CString::new(name).map_err(|_| missing())?;
            // SAFETY: `manager` is valid per `Assets::new`, and `name` is NUL-terminated.
            let asset = unsafe { AAssetManager_open(self.manager, name.as_ptr(), STREAMING) };
            if asset.is_null() {
                return Err(missing());
            }
            Ok(Box::new(Asset(asset)))
        }
    }

    /// One asset open for reading, closed when dropped.
    struct Asset(*mut AAsset);

    impl Read for Asset {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            // SAFETY: the asset is open until this drops, and `buf` holds `buf.len()` bytes.
            let read = unsafe { AAsset_read(self.0, buf.as_mut_ptr().cast(), buf.len()) };
            usize::try_from(read).map_err(|_| std::io::Error::other("the asset could not be read"))
        }
    }

    impl Drop for Asset {
        fn drop(&mut self) {
            // SAFETY: the asset was opened by `Assets::open` and is closed once, here.
            unsafe { AAsset_close(self.0) };
        }
    }
}
