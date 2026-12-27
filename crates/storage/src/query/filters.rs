//! docs/engineering/shape.yaml, Filter

use std::cell::Cell;

use value::{Object, Value};

use super::{Environ, Expression, FieldPath, Refused};
use crate::data::Data;

pub struct Filters<'a> {
    expressions: &'a [Expression],
    declared: &'a [String],
    touched: Vec<Cell<bool>>,
}

struct Row<'a> {
    system: [(&'static str, Value); 2],
    fields: &'a Object,
    filters: &'a Filters<'a>,
}

impl Environ for Row<'_> {
    fn field(&self, path: &FieldPath) -> Option<&Value> {
        let root = path.root();
        for (field, touched) in self.filters.declared.iter().zip(&self.filters.touched) {
            if Data::head(field) == root {
                touched.set(true);
            }
        }
        (self.system.iter())
            .find(|(name, _)| path.segments() == [*name])
            .map(|(_, value)| value)
            .or_else(|| path.within(self.fields))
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
        let row = Row {
            system: [
                ("_id", Value::String(id.to_owned())),
                ("_creationTime", Value::Float64(creation_time)),
            ],
            fields,
            filters: self,
        };
        Expression::junction(self.expressions, &row, false)
    }

    #[must_use]
    pub fn disclosed(&self) -> Vec<String> {
        (self.declared.iter().zip(&self.touched))
            .filter(|(_, touched)| touched.get())
            .map(|(field, _)| field.clone())
            .collect()
    }
}
