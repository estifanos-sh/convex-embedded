use rustc_hash::FxHashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct HydratedFieldKey {
    pub(crate) table: String,
    pub(crate) row_id: String,
    pub(crate) field: String,
    pub(crate) version: i64,
}

/// What a cached value holds, which the cache charges against its bound.
pub(crate) trait Charged {
    fn charged(&self) -> usize;
}

#[derive(Debug)]
struct Entry<T> {
    value: T,
    bytes: usize,
    touched: u64,
}

/// Transient cache for hydrated field documents, bounded in entries and bytes: the least
/// recently used are evicted to keep within the bounds, a field larger than the byte bound
/// included, so no field is held past its job because it was the last one stored.
#[derive(Debug)]
pub(crate) struct HydratedFieldCache<T> {
    entries: FxHashMap<HydratedFieldKey, Entry<T>>,
    max_entries: usize,
    max_bytes: usize,
    used_bytes: usize,
    clock: u64,
}

impl<T: Charged> HydratedFieldCache<T> {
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

    /// The value at `key`, read in place. It may change what it holds without moving its charge:
    /// a value changes what it holds only between its removal and its insertion back.
    pub(crate) fn get_mut(&mut self, key: &HydratedFieldKey) -> Option<&mut T> {
        self.clock = self.clock.wrapping_add(1);
        let entry = self.entries.get_mut(key)?;
        entry.touched = self.clock;
        Some(&mut entry.value)
    }

    pub(crate) fn remove(&mut self, key: &HydratedFieldKey) -> Option<T> {
        let entry = self.entries.remove(key)?;
        self.used_bytes = self.used_bytes.saturating_sub(entry.bytes);
        Some(entry.value)
    }

    pub(crate) fn insert(&mut self, key: HydratedFieldKey, value: T) {
        self.clock = self.clock.wrapping_add(1);
        if let Some(previous) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(previous.bytes);
        }
        let bytes = value.charged();
        self.entries.insert(
            key,
            Entry {
                value,
                bytes,
                touched: self.clock,
            },
        );
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        while self.entries.len() > self.max_entries || self.used_bytes > self.max_bytes {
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
