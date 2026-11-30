//! Where a table's document validator types `v.id`, compiled once per table: the subtrees a row's
//! references sit in, so localizing a row walks only them. A union's members fold into one shape
//! (`docs/spec/fields/lineage.yaml, Row`). The TypeScript walk (`schema/id.ts` `Walk`) is the same
//! compile.

use sequence::Kind;
use value::Value;

use crate::error::StorageError;

/// Answers the id a position holding `id`, of one of the tables given, is rewritten to.
pub type Bind<'a> = dyn FnMut(&[String], &str) -> Result<Option<String>, StorageError> + 'a;

#[derive(Debug, Default)]
pub struct Walk {
    /// The tables an id at this position may name; empty where no id sits here.
    tables: Vec<String>,
    fields: Vec<(String, Walk)>,
    items: Option<Box<Walk>>,
    values: Option<Box<Walk>>,
}

impl Walk {
    /// The references `validator` declares beside a table's merge fields as one map, if any.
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

    /// The references of `field`, a dotted path of object fields inside this shape.
    pub(crate) fn field(&self, field: &str) -> Option<&Self> {
        let mut shape = self;
        for segment in field.split('.') {
            shape = shape
                .fields
                .iter()
                .find_map(|(name, child)| (name == segment).then_some(child))?;
        }
        Some(shape)
    }

    /// The tables an id at this position may name; empty where no id sits here.
    #[must_use]
    pub fn tables(&self) -> &[String] {
        &self.tables
    }

    /// Every table an id anywhere inside this shape may name, added to `out`.
    pub(crate) fn every<'s>(&'s self, out: &mut Vec<&'s str>) {
        out.extend(self.tables.iter().map(String::as_str));
        for (_, child) in &self.fields {
            child.every(out);
        }
        for inner in [&self.items, &self.values].into_iter().flatten() {
            inner.every(out);
        }
    }

    /// The shapes a value inside one of this shape takes, in the order [`Self::rewrite`] applies
    /// them: under an object's field `name`, the field it declares, then its record's values;
    /// under `None`, an array's items.
    pub fn inside<'s>(&'s self, name: Option<&str>, out: &mut Vec<&'s Self>) {
        match name {
            Some(name) => {
                out.extend(
                    self.fields
                        .iter()
                        .find_map(|(held, child)| (held == name).then_some(child)),
                );
                out.extend(self.values.as_deref());
            }
            None => out.extend(self.items.as_deref()),
        }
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
            match self.fields.iter_mut().find(|(held, _)| *held == name) {
                Some((_, held)) => held.merge(child),
                None => self.fields.push((name, child)),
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

    /// The JSON pointer of every id `value` carries where this shape types one.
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

    /// The object `row` encodes with every id in it that `bind` answers rewritten: only the
    /// fields this shape types an id in are built, every other copied as its own encoding.
    /// `None` when none changed.
    pub(crate) fn rewrite_encoded(
        &self,
        row: &value::Shared,
        bind: &mut Bind<'_>,
    ) -> Result<Option<value::Shared>, StorageError> {
        let mut changed = Vec::new();
        for (name, bytes) in value::Entries::new(row.bytes()).map_err(crate::data::refused)? {
            let child = self
                .fields
                .iter()
                .find_map(|(held, child)| (held == name).then_some(child));
            if child.is_none() && self.values.is_none() {
                continue;
            }
            let mut field = Value::decode(bytes).map_err(crate::data::refused)?;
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
        if changed.is_empty() {
            return Ok(None);
        }
        let mut patch = changed
            .iter()
            .map(|(name, bytes)| (*name, Some(bytes.as_slice())))
            .collect::<Vec<_>>();
        let bytes = row.patched(&mut patch).map_err(crate::data::refused)?;
        Ok(Some(value::Shared::new(bytes.into_boxed_slice())))
    }

    /// Rewrites every id in `value` that `bind` answers, given the tables its position may name;
    /// whether any changed.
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
