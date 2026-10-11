use std::cell::Cell;

use value::{Object, Value};

use super::{Environ, Expression, FieldPath, Refused};

/// A query's filters, which every row it hands on passes, noting each collaborative field of
/// `declared` an evaluation reaches: a filter that reads one discloses it.
pub struct Filters<'a> {
    expressions: &'a [Expression],
    declared: &'a [String],
    touched: Vec<Cell<bool>>,
}

/// A row as a filter reads it: its fields, and `_id` and `_creationTime` beside them when they
/// are not among them.
struct Row<'a> {
    system: Option<(Value, Value)>,
    fields: &'a Object,
    filters: &'a Filters<'a>,
}

impl Environ for Row<'_> {
    fn field(&self, path: &FieldPath) -> Option<&Value> {
        let root = path.root();
        for (field, touched) in self.filters.declared.iter().zip(&self.filters.touched) {
            if field.split('.').next() == Some(root) {
                touched.set(true);
            }
        }
        match (&self.system, root, path.segments().len()) {
            (Some((id, _)), "_id", 1) => Some(id),
            (Some((_, creation_time)), "_creationTime", 1) => Some(creation_time),
            _ => path.within(self.fields),
        }
    }
}

impl<'a> Filters<'a> {
    #[must_use]
    pub fn new(expressions: &'a [Expression], declared: &'a [String]) -> Self {
        Self {
            expressions,
            declared,
            touched: declared.iter().map(|_| Cell::new(false)).collect(),
        }
    }

    /// Whether a stored row, its fields beside its id and creation time, passes every filter.
    pub fn passes(&self, id: &str, creation_time: f64, fields: &Object) -> Result<bool, Refused> {
        if self.expressions.is_empty() {
            return Ok(true);
        }
        self.all(&Row {
            system: Some((Value::String(id.to_owned()), Value::Float64(creation_time))),
            fields,
            filters: self,
        })
    }

    /// Whether a whole document, `_id` and `_creationTime` among its fields, passes every filter.
    pub fn admits(&self, document: &Object) -> Result<bool, Refused> {
        self.all(&Row {
            system: None,
            fields: document,
            filters: self,
        })
    }

    fn all(&self, row: &Row<'_>) -> Result<bool, Refused> {
        for expression in self.expressions {
            if !expression.passes(row)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The collaborative fields an evaluation reached.
    #[must_use]
    pub fn disclosed(&self) -> Vec<String> {
        self.declared
            .iter()
            .zip(&self.touched)
            .filter(|(_, touched)| touched.get())
            .map(|(field, _)| field.clone())
            .collect()
    }
}
