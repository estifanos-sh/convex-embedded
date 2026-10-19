//! Where a table's document validator types `v.id`, compiled once per table: the subtrees a row's
//! references sit in, so localizing a row walks only them. A union's members fold into one shape,
//! and a tree node's undeclared `children` hold nodes of its own shape. The TypeScript walk
//! (`schema/id.ts` `Walk`) is the same compile, held to it by the id-walk parity harness.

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
    /// An object validator that declares no `children`: a tree renders each node with the
    /// `children` its validator never declares, each a node of the same shape.
    children: bool,
}

impl Walk {
    /// The references `validator` declares, or `None` when it types no id anywhere.
    pub fn compile(validator: &Value) -> Option<Self> {
        let mut shape = Self::default();
        match validator.get("type").and_then(Value::as_str)? {
            "id" => shape
                .tables
                .push(validator.get("tableName")?.as_str()?.to_owned()),
            "object" => {
                let fields = validator.get("value")?.as_object()?;
                for (name, field) in fields {
                    if let Some(child) = field.get("fieldType").and_then(Self::compile) {
                        shape.fields.push((name.to_owned(), child));
                    }
                }
                shape.children = !fields.contains_key("children");
            }
            "array" => shape.items = Self::compile(validator.get("value")?).map(Box::new),
            "record" => {
                shape.values = validator
                    .get("values")
                    .and_then(|values| values.get("fieldType"))
                    .and_then(Self::compile)
                    .map(Box::new);
            }
            "union" => {
                for member in validator.get("value")?.as_array()? {
                    if let Some(member) = Self::compile(member) {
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
                let declared = self.fields.iter().any(|(name, _)| name == "children");
                if let (true, false, Some(value::Value::Array(nodes))) =
                    (self.children, declared, object.get("children"))
                {
                    for (index, node) in nodes.iter().enumerate() {
                        self.references(node, &format!("{}/{index}", pointer("children")), out);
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
                let declared = self.fields.iter().any(|(name, _)| name == "children");
                if let (true, false, Some(value::Value::Array(nodes))) =
                    (self.children, declared, object.get_mut("children"))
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
