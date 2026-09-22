#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, LazyLock, Weak};

#[cfg(not(target_arch = "wasm32"))]
use crate::guarded::Guarded;
#[cfg(not(target_arch = "wasm32"))]
use std::{fs::OpenOptions, path::Path};

#[cfg(not(target_arch = "wasm32"))]
use rustc_hash::FxHashMap;

#[cfg(not(target_arch = "wasm32"))]
use super::StorageError;

#[cfg(not(target_arch = "wasm32"))]
static PATH_OWNERS: LazyLock<Guarded<FxHashMap<String, Weak<OwnerLease>>>> =
    LazyLock::new(|| Guarded::new(FxHashMap::default()));

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct OwnerLease {
    _file: std::fs::File,
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn owner_lease(
    path: &str,
    path_key: &str,
) -> Result<Option<Arc<OwnerLease>>, StorageError> {
    if path == ":memory:" || path.starts_with("file::memory:") {
        return Ok(None);
    }
    let mut owners = PATH_OWNERS.lock();
    if owners.get(path_key).and_then(Weak::upgrade).is_some() {
        return Err(StorageError::Owner(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "this process already owns the physical store",
        )));
    }
    let owner_extension = Path::new(path_key).extension().map_or_else(
        || "owner".to_owned(),
        |extension| format!("{}.owner", extension.to_string_lossy()),
    );
    let owner_path = Path::new(path_key).with_extension(owner_extension);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(owner_path)?;
    file.try_lock()
        .map_err(|error| StorageError::Owner(error.into()))?;
    let lease = Arc::new(OwnerLease { _file: file });
    owners.insert(path_key.to_owned(), Arc::downgrade(&lease));
    Ok(Some(lease))
}
