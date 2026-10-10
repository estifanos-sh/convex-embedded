use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct HydratedFieldKey {
    pub(crate) table: String,
    pub(crate) row_id: String,
    pub(crate) field: String,
    pub(crate) version: i64,
}

/// A field by table, row and field name, whatever its version.
type FieldKey = (String, String, String);

impl HydratedFieldKey {
    fn field(&self) -> FieldKey {
        (self.table.clone(), self.row_id.clone(), self.field.clone())
    }
}

/// The hydrated fields this store holds, each at one version. A field stays while a store job
/// uses it, while it has a pending local write, or while this session has written it and its
/// row is still on the device: those events alone decide, never a bound. A job's end drops every
/// field none of them holds ([`Self::unwritten`], [`Self::settle`]), and a row's delete drops its
/// fields ([`Self::forget_row`]).
#[derive(Debug)]
pub(crate) struct ResidentFields<T> {
    fields: FxHashMap<FieldKey, (i64, T)>,
    /// The fields this session wrote whose rows are still here.
    written: FxHashSet<FieldKey>,
    /// The fields the transaction in flight writes: they join `written` when it commits, and a
    /// rollback forgets them.
    staged: FxHashSet<FieldKey>,
}

impl<T> Default for ResidentFields<T> {
    fn default() -> Self {
        Self {
            fields: FxHashMap::default(),
            written: FxHashSet::default(),
            staged: FxHashSet::default(),
        }
    }
}

impl<T> ResidentFields<T> {
    /// The field at `key`'s version, read in place.
    pub(crate) fn get_mut(&mut self, key: &HydratedFieldKey) -> Option<&mut T> {
        self.fields
            .get_mut(&key.field())
            .filter(|(version, _)| *version == key.version)
            .map(|(_, value)| value)
    }

    /// The field at `key`'s version, taken out.
    pub(crate) fn remove(&mut self, key: &HydratedFieldKey) -> Option<T> {
        let field = key.field();
        if self
            .fields
            .get(&field)
            .is_none_or(|(version, _)| *version != key.version)
        {
            return None;
        }
        self.fields.remove(&field).map(|(_, value)| value)
    }

    /// Hold `value` as the field at `key`'s version, in place of any other version of it.
    pub(crate) fn insert(&mut self, key: &HydratedFieldKey, value: T) {
        self.fields.insert(key.field(), (key.version, value));
    }

    /// Record that the transaction in flight writes the field at `key`.
    pub(crate) fn write(&mut self, key: &HydratedFieldKey) {
        self.staged.insert(key.field());
    }

    /// The transaction in flight committed: the fields it wrote are written.
    pub(crate) fn commit(&mut self) {
        self.written.extend(self.staged.drain());
    }

    /// The transaction in flight rolled back: it wrote nothing.
    pub(crate) fn rollback(&mut self) {
        self.staged.clear();
    }

    /// The row `row_id` of `table` left the device: none of `fields` stays.
    pub(crate) fn forget_row<'a>(
        &mut self,
        table: &str,
        row_id: &str,
        fields: impl IntoIterator<Item = &'a str>,
    ) {
        for field in fields {
            let key = (table.to_owned(), row_id.to_owned(), field.to_owned());
            self.written.remove(&key);
            self.staged.remove(&key);
            self.fields.remove(&key);
        }
    }

    /// The fields held that this session has not written: a job's end keeps each only while it
    /// has a pending write.
    pub(crate) fn unwritten(&self) -> Vec<FieldKey> {
        self.fields
            .keys()
            .filter(|field| !self.written.contains(*field))
            .cloned()
            .collect()
    }

    /// Drop each of `fields`.
    pub(crate) fn settle(&mut self, fields: &[FieldKey]) {
        for field in fields {
            self.fields.remove(field);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.fields.clear();
        self.written.clear();
        self.staged.clear();
    }
}
