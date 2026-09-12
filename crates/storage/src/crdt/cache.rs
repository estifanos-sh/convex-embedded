use rustc_hash::FxHashMap;

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct HydratedFieldKey {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub version: i64,
}

#[allow(dead_code)]
#[derive(Debug)]
struct Entry<T> {
    value: T,
    bytes: usize,
    touched: u64,
}

/// Strictly bounded transient cache for hydrated field documents. It is deliberately generic so
/// the repository layer can test eviction independently of the merge engine.
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) struct HydratedFieldCache<T> {
    entries: FxHashMap<HydratedFieldKey, Entry<T>>,
    max_entries: usize,
    max_bytes: usize,
    used_bytes: usize,
    clock: u64,
}

#[allow(dead_code)]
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

    pub(crate) fn get_mut(&mut self, key: &HydratedFieldKey) -> Option<&mut T> {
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

    pub(crate) fn remove_field(&mut self, table: &str, row_id: &str, field: &str) {
        let keys = self
            .entries
            .keys()
            .filter(|candidate| {
                candidate.table == table && candidate.row_id == row_id && candidate.field == field
            })
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            self.remove(&key);
        }
    }

    pub(crate) fn insert(&mut self, key: HydratedFieldKey, value: T, bytes: usize) {
        if self.max_entries == 0 || bytes > self.max_bytes {
            return;
        }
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

    #[must_use]
    pub(crate) fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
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
        assert_eq!(cache.used_bytes(), 4);
    }

    #[test]
    fn cache_keeps_distinct_manifest_versions() {
        let mut cache = HydratedFieldCache::new(2, 8);
        cache.insert(key("body", 1), 1, 2);
        cache.insert(key("body", 2), 2, 2);
        assert_eq!(cache.get_mut(&key("body", 1)), Some(&mut 1));
        assert_eq!(cache.get_mut(&key("body", 2)), Some(&mut 2));
    }

    #[test]
    fn cache_removes_all_versions_for_one_field_only() {
        let mut cache = HydratedFieldCache::new(4, 16);
        cache.insert(key("body", 1), 1, 2);
        cache.insert(key("body", 2), 2, 2);
        cache.insert(key("title", 1), 3, 2);
        cache.remove_field("issues", "row", "body");
        assert!(cache.get_mut(&key("body", 1)).is_none());
        assert!(cache.get_mut(&key("body", 2)).is_none());
        assert_eq!(cache.get_mut(&key("title", 1)), Some(&mut 3));
        assert_eq!(cache.used_bytes(), 2);
    }
}
