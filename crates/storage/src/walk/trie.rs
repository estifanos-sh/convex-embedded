//! docs/spec/storage/layout.md, Walk

use std::collections::BTreeMap;

use sequence::Kind;
use value::{Entries, Value};

use super::Bind;
use crate::error::StorageError;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Walk {
    tables: Vec<String>,
    fields: BTreeMap<String, Walk>,
    items: Option<Box<Walk>>,
    values: Option<Box<Walk>>,
}

impl Walk {
    pub(super) const NONE: Self = Self {
        tables: Vec::new(),
        fields: BTreeMap::new(),
        items: None,
        values: None,
    };

    pub fn compile(validator: &Value, declared: Option<&Kind>) -> Option<Self> {
        let mut walk = Self::default();
        match validator.get("type").and_then(Value::as_str)? {
            "id" => walk
                .tables
                .push(validator.get("tableName")?.as_str()?.to_owned()),
            "object" => {
                let keys = match declared {
                    Some(Kind::Map(keys)) => keys.as_slice(),
                    _ => &[],
                };
                walk.fields = (validator.get("value")?.as_object()?.iter())
                    .filter_map(|(name, field)| {
                        let kind = keys.iter().find(|(key, _)| key == name);
                        let child =
                            Self::compile(field.get("fieldType")?, kind.map(|(_, kind)| kind))?;
                        Some((name.to_owned(), child))
                    })
                    .collect();
            }
            "array" => {
                let item = match declared {
                    Some(Kind::List(item) | Kind::Tree(item)) => Some(&**item),
                    _ => None,
                };
                walk.items = Self::compile(validator.get("value")?, item).map(Box::new);
            }
            "record" => {
                walk.values = (validator.get("values"))
                    .and_then(|values| Self::compile(values.get("fieldType")?, None))
                    .map(Box::new);
            }
            "union" => {
                for member in validator.get("value")?.as_array()? {
                    if let Some(member) = Self::compile(member, declared) {
                        walk.merge(member);
                    }
                }
            }
            _ => return None,
        }
        (walk != Self::NONE).then_some(walk)
    }

    pub(crate) fn field(&self, field: &str) -> Option<&Self> {
        field
            .split('.')
            .try_fold(self, |walk, name| walk.fields.get(name))
    }

    #[must_use]
    pub fn tables(&self) -> &[String] {
        &self.tables
    }

    pub(crate) fn every<'s>(&'s self, out: &mut Vec<&'s str>) {
        out.extend(self.tables.iter().map(String::as_str));
        for child in (self.fields.values())
            .chain(self.items.as_deref())
            .chain(self.values.as_deref())
        {
            child.every(out);
        }
    }

    pub(super) fn under<'s>(&'s self, name: Option<&str>) -> impl Iterator<Item = &'s Self> {
        let (first, second) = name.map_or((self.items.as_deref(), None), |name| {
            (self.fields.get(name), self.values.as_deref())
        });
        first.into_iter().chain(second)
    }

    fn merge(&mut self, other: Self) {
        for table in other.tables {
            if !self.tables.contains(&table) {
                self.tables.push(table);
            }
        }
        for (name, child) in other.fields {
            self.fields.entry(name).or_default().merge(child);
        }
        for (held, other) in [
            (&mut self.items, other.items),
            (&mut self.values, other.values),
        ] {
            if let Some(other) = other {
                held.get_or_insert_default().merge(*other);
            }
        }
    }

    pub fn references(&self, value: &Value, at: &str, out: &mut Vec<String>) {
        match value {
            Value::String(_) if !self.tables.is_empty() => out.push(at.to_owned()),
            Value::Object(object) => {
                for (name, field) in object.iter() {
                    for walk in self.under(Some(name)) {
                        let token = name.replace('~', "~0").replace('/', "~1");
                        walk.references(field, &format!("{at}/{token}"), out);
                    }
                }
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    for walk in self.under(None) {
                        walk.references(item, &format!("{at}/{index}"), out);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn rewrite_encoded(
        &self,
        row: &[u8],
        bind: &mut Bind<'_>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let changed = self.rebound(row, bind)?;
        if changed.is_empty() {
            return Ok(None);
        }
        let mut patch = (changed.iter())
            .map(|(name, bytes)| (*name, Some(bytes.as_slice())))
            .collect::<Vec<_>>();
        Entries::patched(row, &mut patch)
            .map(Some)
            .map_err(unpulled)
    }

    /// docs/spec/storage/ids.md, Cost, Unnamed
    pub(crate) fn rebound<'r>(
        &self,
        row: &'r [u8],
        bind: &mut Bind<'_>,
    ) -> Result<Vec<(&'r str, Vec<u8>)>, StorageError> {
        let mut changed = Vec::new();
        for (name, bytes) in Entries::new(row).map_err(unpulled)? {
            if self.under(Some(name)).next().is_none() {
                continue;
            }
            #[cfg(feature = "counters")]
            crate::REBOUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let mut field = Value::decode(bytes).map_err(unpulled)?;
            if self.rewrite_under(Some(name), &mut field, bind)? {
                changed.push((name, field.encode()));
            }
        }
        Ok(changed)
    }

    pub fn rewrite(&self, value: &mut Value, bind: &mut Bind<'_>) -> Result<bool, StorageError> {
        match value {
            Value::String(id) if !self.tables.is_empty() => {
                let Some(bound) = bind(&self.tables, id)?.filter(|bound| bound != id) else {
                    return Ok(false);
                };
                *id = bound;
                Ok(true)
            }
            Value::Object(object) => object.iter_mut().try_fold(false, |moved, (name, field)| {
                Ok(self.rewrite_under(Some(name), field, bind)? || moved)
            }),
            Value::Array(items) => items.iter_mut().try_fold(false, |moved, item| {
                Ok(self.rewrite_under(None, item, bind)? || moved)
            }),
            _ => Ok(false),
        }
    }

    fn rewrite_under(
        &self,
        name: Option<&str>,
        value: &mut Value,
        bind: &mut Bind<'_>,
    ) -> Result<bool, StorageError> {
        self.under(name)
            .try_fold(false, |moved, walk| Ok(walk.rewrite(value, bind)? || moved))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unpulled(refusal: value::Refusal) -> StorageError {
    StorageError::undecoded("a pulled row", refusal.to_string())
}
