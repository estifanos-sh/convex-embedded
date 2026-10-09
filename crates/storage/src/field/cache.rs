use rustc_hash::FxHashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct HydratedFieldKey {
    pub(crate) table: String,
    pub(crate) row_id: String,
    pub(crate) field: String,
    pub(crate) version: i64,
}

#[derive(Debug)]
struct Entry<T> {
    value: T,
    bytes: usize,
    touched: u64,
}

/// Transient cache for hydrated field documents, bounded in entries and bytes. The field stored
/// last is always held, whatever its size, so a field past the byte bound is extended in place
/// like any other instead of being hydrated again on every edit; the least recently used others
/// are evicted to keep within the bounds. It is generic so eviction is tested apart from the
/// merge engine.
#[derive(Debug)]
pub(crate) struct HydratedFieldCache<T> {
    entries: FxHashMap<HydratedFieldKey, Entry<T>>,
    max_entries: usize,
    max_bytes: usize,
    used_bytes: usize,
    clock: u64,
}

impl<T> HydratedFieldCache<T> {
    #[must_use]
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: FxHashMap::default(),
            max_entries,
            max_bytes,
            used_bytes: 0,
            clock: 0,
        }
    }

    pub(crate) fn get_mut_with_bytes(&mut self, key: &HydratedFieldKey) -> Option<(&mut T, usize)> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self.entries.get_mut(key)?;
        entry.touched = self.clock;
        Some((&mut entry.value, entry.bytes))
    }

    pub(crate) fn remove(&mut self, key: &HydratedFieldKey) -> Option<(T, usize)> {
        let entry = self.entries.remove(key)?;
        self.used_bytes = self.used_bytes.saturating_sub(entry.bytes);
        Some((entry.value, entry.bytes))
    }

    pub(crate) fn insert(&mut self, key: HydratedFieldKey, value: T, bytes: usize) {
        self.clock = self.clock.wrapping_add(1);
        if let Some(previous) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(previous.bytes);
        }
        self.entries.insert(
            key,
            Entry {
                value,
                bytes,
                touched: self.clock,
            },
        );
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        while self.entries.len() > 1
            && (self.entries.len() > self.max_entries || self.used_bytes > self.max_bytes)
        {
            let Some(key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.touched)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&key) {
                self.used_bytes = self.used_bytes.saturating_sub(entry.bytes);
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.used_bytes = 0;
    }
}
