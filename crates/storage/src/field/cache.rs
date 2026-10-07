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

    #[cfg(test)]
    fn get_mut(&mut self, key: &HydratedFieldKey) -> Option<&mut T> {
        self.get_mut_with_bytes(key).map(|(value, _)| value)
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

#[cfg(test)]
mod tests {
    use super::{HydratedFieldCache, HydratedFieldKey};

    fn key(field: &str, version: i64) -> HydratedFieldKey {
        HydratedFieldKey {
            table: "issues".to_owned(),
            row_id: "row".to_owned(),
            field: field.to_owned(),
            version,
        }
    }

    #[test]
    fn cache_evicts_the_least_recently_used_entry_under_its_byte_bound() {
        let mut cache = HydratedFieldCache::new(2, 5);
        cache.insert(key("a", 1), 1, 2);
        cache.insert(key("b", 1), 2, 2);
        assert_eq!(cache.get_mut(&key("a", 1)), Some(&mut 1));
        cache.insert(key("c", 1), 3, 2);
        assert!(cache.get_mut(&key("b", 1)).is_none());
        assert_eq!(cache.get_mut(&key("a", 1)), Some(&mut 1));
        assert_eq!(cache.get_mut(&key("c", 1)), Some(&mut 3));
        assert_eq!(cache.used_bytes, 4);
    }

    /// The field stored last is held whatever its size, so a field past the byte bound is edited
    /// from the cache like any other; the others are evicted least recently used first, and the
    /// cache keeps within both bounds whenever it holds more than that one field.
    #[test]
    fn cache_holds_the_field_stored_last_whatever_its_size() {
        hegel::Hegel::new(|tc: hegel::TestCase| {
            let mut cache = HydratedFieldCache::new(3, 16);
            let writes: Vec<(usize, usize)> = tc.draw(
                hegel::generators::vecs(hegel::generators::tuples2(
                    hegel::generators::integers::<usize>().max_value(5),
                    hegel::generators::integers::<usize>().max_value(40),
                ))
                .min_size(1)
                .max_size(24),
            );
            for (field, bytes) in writes {
                let stored = key(&field.to_string(), 1);
                cache.insert(stored.clone(), field, bytes);
                assert_eq!(cache.get_mut(&stored), Some(&mut { field }));
                assert!(
                    cache.entries.len() == 1
                        || (cache.entries.len() <= 3 && cache.used_bytes <= 16),
                    "{} entries of {} bytes",
                    cache.entries.len(),
                    cache.used_bytes
                );
            }
        })
        .settings(testkit::settings(200))
        .run();
    }

    #[test]
    fn cache_keeps_distinct_manifest_versions() {
        let mut cache = HydratedFieldCache::new(2, 8);
        cache.insert(key("body", 1), 1, 2);
        cache.insert(key("body", 2), 2, 2);
        assert_eq!(cache.get_mut(&key("body", 1)), Some(&mut 1));
        assert_eq!(cache.get_mut(&key("body", 2)), Some(&mut 2));
    }
}
