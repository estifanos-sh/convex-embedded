use std::cell::Cell;

use value::{Object, Value};

use super::{Environ, Expression, FieldPath, Refused};

pub struct Filters<'a> {
    expressions: &'a [Expression],
    declared: &'a [String],
    touched: Vec<Cell<bool>>,
}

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

    fn all(&self, row: &Row<'_>) -> Result<bool, Refused> {
        for expression in self.expressions {
            if !expression.passes(row)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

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
