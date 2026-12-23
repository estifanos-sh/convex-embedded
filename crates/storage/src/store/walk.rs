//! docs/spec/fields/lineage.yaml, Row
//! docs/spec/storage/layout.md, Walk

use sequence::Kind;
use value::Value;

use crate::error::StorageError;

pub type Bind<'a> = dyn FnMut(&[String], &str) -> Result<Option<String>, StorageError> + 'a;

#[derive(Debug, Default)]
pub struct Walk {
    tables: Vec<String>,
    fields: Vec<(String, Walk)>,
    items: Option<Box<Walk>>,
    values: Option<Box<Walk>>,
}

impl Walk {
    pub fn compile(validator: &Value, declared: Option<&Kind>) -> Option<Self> {
        let mut shape = Self::default();
        match validator.get("type").and_then(Value::as_str)? {
            "id" => shape
                .tables
                .push(validator.get("tableName")?.as_str()?.to_owned()),
            "object" => {
                let keys = match declared {
                    Some(Kind::Map(keys)) => keys.as_slice(),
                    _ => &[],
                };
                for (name, field) in validator.get("value")?.as_object()? {
                    let kind = keys
                        .iter()
                        .find_map(|(key, kind)| (key == name).then_some(kind));
                    if let Some(child) = field
                        .get("fieldType")
                        .and_then(|field| Self::compile(field, kind))
                    {
                        shape.fields.push((name.to_owned(), child));
                    }
                }
                shape.fields.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
            }
            "array" => {
                let item = match declared {
                    Some(Kind::List(item) | Kind::Tree(item)) => Some(&**item),
                    _ => None,
                };
                shape.items = Self::compile(validator.get("value")?, item).map(Box::new);
            }
            "record" => {
                shape.values = validator
                    .get("values")
                    .and_then(|values| values.get("fieldType"))
                    .and_then(|values| Self::compile(values, None))
                    .map(Box::new);
            }
            "union" => {
                for member in validator.get("value")?.as_array()? {
                    if let Some(member) = Self::compile(member, declared) {
                        shape.merge(member);
                    }
                }
            }
            _ => return None,
        }
        (!shape.empty()).then_some(shape)
    }

    pub(crate) fn field(&self, field: &str) -> Option<&Self> {
        let mut shape = self;
        for segment in field.split('.') {
            shape = shape.child(segment)?;
        }
        Some(shape)
    }

    #[must_use]
    pub fn tables(&self) -> &[String] {
        &self.tables
    }

    pub(crate) fn every<'s>(&'s self, out: &mut Vec<&'s str>) {
        out.extend(self.tables.iter().map(String::as_str));
        for (_, child) in &self.fields {
            child.every(out);
        }
        for inner in [&self.items, &self.values].into_iter().flatten() {
            inner.every(out);
        }
    }

    pub fn inside<'s>(&'s self, name: Option<&str>, out: &mut Vec<&'s Self>) {
        match name {
            Some(name) => {
                out.extend(self.child(name));
                out.extend(self.values.as_deref());
            }
            None => out.extend(self.items.as_deref()),
        }
    }

    fn at(&self, name: &str) -> Result<usize, usize> {
        self.fields
            .binary_search_by(|(held, _)| held.as_str().cmp(name))
    }

    fn child(&self, name: &str) -> Option<&Self> {
        self.at(name).ok().map(|at| &self.fields[at].1)
    }

    fn empty(&self) -> bool {
        self.tables.is_empty()
            && self.fields.is_empty()
            && self.items.is_none()
            && self.values.is_none()
    }

    fn merge(&mut self, other: Self) {
        for table in other.tables {
            if !self.tables.contains(&table) {
                self.tables.push(table);
            }
        }
        for (name, child) in other.fields {
            match self.at(&name) {
                Ok(at) => self.fields[at].1.merge(child),
                Err(at) => self.fields.insert(at, (name, child)),
            }
        }
        for (held, other) in [
            (&mut self.items, other.items),
            (&mut self.values, other.values),
        ] {
            match (held.as_mut(), other) {
                (Some(held), Some(other)) => held.merge(*other),
                (None, other) => *held = other,
                (Some(_), None) => {}
            }
        }
    }

    pub fn references(&self, value: &value::Value, at: &str, out: &mut Vec<String>) {
        match value {
            value::Value::String(_) if !self.tables.is_empty() => out.push(at.to_owned()),
            value::Value::Object(object) => {
                let pointer =
                    |name: &str| format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"));
                for (name, child) in &self.fields {
                    if let Some(field) = object.get(name) {
                        child.references(field, &pointer(name), out);
                    }
                }
                if let Some(values) = &self.values {
                    for (name, field) in object.iter() {
                        values.references(field, &pointer(name), out);
                    }
                }
            }
            value::Value::Array(items) => {
                if let Some(item) = &self.items {
                    for (index, value) in items.iter().enumerate() {
                        item.references(value, &format!("{at}/{index}"), out);
                    }
                }
            }
            _ => {}
        }
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub(crate) fn ids<'w>(&'w self, fields: &value::Object, out: &mut Vec<Named<'w>>) {
        Self::named(&[self], fields.iter(), out);
    }

    fn stored<'w>(
        &'w self,
        fields: value::Fields<'_>,
        out: &mut Vec<Named<'w>>,
    ) -> Result<(), value::Refusal> {
        let mut inner = Vec::new();
        for (name, bytes) in fields {
            inner.clear();
            self.inside(Some(name), &mut inner);
            if !inner.is_empty() {
                Self::found(&inner, &Value::decode(bytes)?, out);
            }
        }
        Ok(())
    }

    fn named<'w, 'v>(
        walks: &[&'w Self],
        fields: impl Iterator<Item = (&'v str, &'v Value)>,
        out: &mut Vec<Named<'w>>,
    ) {
        let mut inner = Vec::new();
        for (name, field) in fields {
            inner.clear();
            for walk in walks {
                walk.inside(Some(name), &mut inner);
            }
            Self::found(&inner, field, out);
        }
    }

    fn found<'w>(walks: &[&'w Self], value: &Value, out: &mut Vec<Named<'w>>) {
        if walks.is_empty() {
            return;
        }
        match value {
            Value::String(text) => {
                let Some(minted) = value::Minted::decode(text) else {
                    return;
                };
                out.extend(
                    walks
                        .iter()
                        .flat_map(|walk| &walk.tables)
                        .find(|table| **table == minted.table)
                        .map(|table| Named {
                            table,
                            bits: minted.bits,
                        }),
                );
            }
            Value::Object(object) => Self::named(walks, object.iter(), out),
            Value::Array(items) => {
                let mut inner = Vec::new();
                for walk in walks {
                    walk.inside(None, &mut inner);
                }
                for item in items {
                    Self::found(&inner, item, out);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn rewrite_encoded(
        &self,
        row: &value::Shared,
        bind: &mut Bind<'_>,
    ) -> Result<Option<value::Shared>, StorageError> {
        let changed = self.rebound(row.bytes(), bind)?;
        if changed.is_empty() {
            return Ok(None);
        }
        let mut patch = changed
            .iter()
            .map(|(name, bytes)| (*name, Some(bytes.as_slice())))
            .collect::<Vec<_>>();
        let bytes = row.patched(&mut patch).map_err(unpulled)?;
        Ok(Some(value::Shared::new(bytes)))
    }

    /// docs/spec/storage/ids.md, Cost, Unnamed
    pub(crate) fn rebound<'r>(
        &self,
        row: &'r [u8],
        bind: &mut Bind<'_>,
    ) -> Result<Vec<(&'r str, Vec<u8>)>, StorageError> {
        let mut changed = Vec::new();
        for (name, bytes) in value::Entries::new(row).map_err(unpulled)? {
            let child = self.child(name);
            if child.is_none() && self.values.is_none() {
                continue;
            }
            #[cfg(feature = "counters")]
            crate::REBOUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut field = Value::decode(bytes).map_err(unpulled)?;
            let mut moved = false;
            if let Some(child) = child {
                moved |= child.rewrite(&mut field, bind)?;
            }
            if let Some(values) = &self.values {
                moved |= values.rewrite(&mut field, bind)?;
            }
            if moved {
                changed.push((name, field.encode()));
            }
        }
        Ok(changed)
    }

    pub fn rewrite(
        &self,
        value: &mut value::Value,
        bind: &mut Bind<'_>,
    ) -> Result<bool, StorageError> {
        let mut changed = false;
        match value {
            value::Value::String(id) if !self.tables.is_empty() => {
                if let Some(bound) = bind(&self.tables, id)? {
                    changed = bound != *id;
                    *id = bound;
                }
            }
            value::Value::Object(object) => {
                for (name, child) in &self.fields {
                    if let Some(field) = object.get_mut(name) {
                        changed |= child.rewrite(field, bind)?;
                    }
                }
                if let Some(values) = &self.values {
                    for field in object.values_mut() {
                        changed |= values.rewrite(field, bind)?;
                    }
                }
            }
            value::Value::Array(items) => {
                if let Some(item) = &self.items {
                    for value in items {
                        changed |= item.rewrite(value, bind)?;
                    }
                }
            }
            _ => {}
        }
        Ok(changed)
    }
}

/// docs/spec/runtime/limits/documents.yaml, Measured; docs/spec/fields/lineage.yaml, Packed
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Named<'w> {
    pub(crate) table: &'w str,
    bits: [u8; 16],
}

impl Named<'_> {
    const fn length(&self) -> usize {
        value::Minted {
            table: self.table,
            bits: self.bits,
        }
        .length()
    }
}

/// docs/spec/runtime/limits/documents.yaml, Measured
pub(crate) struct Measure<'w> {
    walk: Option<&'w Walk>,
    lengths: std::collections::BTreeMap<&'w str, usize>,
}

impl<'w> Measure<'w> {
    pub(crate) const fn new(walk: Option<&'w Walk>) -> Self {
        Self {
            walk,
            lengths: std::collections::BTreeMap::new(),
        }
    }

    pub(crate) fn object(&self, fields: &value::Object) -> Vec<Named<'w>> {
        let mut ids = Vec::new();
        if let Some(walk) = self.walk {
            walk.ids(fields, &mut ids);
        }
        ids
    }

    /// docs/spec/fields/lineage.yaml, Counted
    pub(crate) fn plain(
        &self,
        fields: &value::Object,
        merged: &[std::sync::Arc<str>],
        audience: Option<&str>,
    ) -> (Vec<Named<'w>>, Option<(&'w str, u32)>) {
        let mut ids = Vec::new();
        let mut numbered = None;
        if let Some(walk) = self.walk {
            let plain = fields
                .iter()
                .filter(|(name, _)| merged.binary_search_by(|held| (**held).cmp(name)).is_err());
            Walk::named(&[walk], plain, &mut ids);
            let own = audience.and_then(|field| {
                let table = walk.field(field)?.tables.first()?;
                let hosted = crate::keyspace::hosted::Hosted::decode(fields.get(field)?.as_str()?)?;
                Some((table, hosted))
            });
            if let Some((table, hosted)) = own {
                numbered = Some((&**table, hosted.table));
                ids.push(Named {
                    table,
                    bits: hosted.internal,
                });
            }
        }
        ids.sort_unstable();
        ids.dedup();
        (ids, numbered)
    }

    pub(crate) fn stored(
        &self,
        fields: value::Fields<'_>,
    ) -> Result<Vec<Named<'w>>, value::Refusal> {
        let mut ids = Vec::new();
        if let Some(walk) = self.walk {
            walk.stored(fields, &mut ids)?;
        }
        Ok(ids)
    }

    pub(crate) fn unknown(&self, ids: &[Named<'w>]) -> Vec<&'w str> {
        let mut unknown: Vec<&'w str> = ids
            .iter()
            .map(|id| id.table)
            .filter(|table| !self.lengths.contains_key(table))
            .collect();
        unknown.sort_unstable();
        unknown.dedup();
        unknown
    }

    pub(crate) fn learn(&mut self, table: &'w str, length: usize) {
        self.lengths.entry(table).or_insert(length);
    }

    pub(crate) fn excess(&self, ids: &[Named<'_>]) -> usize {
        ids.iter()
            .map(|id| {
                let length = id.length();
                let hosted = self.lengths.get(id.table).copied().unwrap_or(length);
                length.saturating_sub(hosted)
            })
            .sum()
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unpulled(refusal: value::Refusal) -> StorageError {
    StorageError::undecoded("a pulled row", refusal.to_string())
}
