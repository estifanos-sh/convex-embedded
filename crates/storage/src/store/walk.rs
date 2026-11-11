//! Where a table's document validator types `v.id`, compiled once per table: the subtrees a row's
//! references sit in, so localizing a row walks only them. A union's members fold into one shape,
//! and the `children` of a node of a tree the schema declares hold nodes of its own shape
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
    children: bool,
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
                shape.items = Self::compile(validator.get("value")?, item).map(|mut items| {
                    items.children = matches!(declared, Some(Kind::Tree(_)));
                    Box::new(items)
                });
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

    fn empty(&self) -> bool {
        self.tables.is_empty()
            && self.fields.is_empty()
            && self.items.is_none()
            && self.values.is_none()
    }

    fn merge(&mut self, other: Self) {
        self.children |= other.children;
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
                if let (true, Some(value::Value::Array(nodes))) =
                    (self.children, object.get("children"))
                {
                    let children = pointer("children");
                    for (index, node) in nodes.iter().enumerate() {
                        self.references(node, &format!("{children}/{index}"), out);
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
                if let (true, Some(value::Value::Array(nodes))) =
                    (self.children, object.get_mut("children"))
                {
                    for node in nodes {
                        changed |= self.rewrite(node, bind)?;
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
