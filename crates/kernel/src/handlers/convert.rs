//! Documents' fields and filter expressions as the store's queries take them.

use storage::query::{Arithmetic, Comparison, Expression, FieldPath};
use storage::ColValue;
use value::{Object, Value};

/// The column a value is: a scalar an index can hold. `None` is a field that is absent.
pub(crate) fn col(value: Option<&Value>) -> Result<ColValue, String> {
    ColValue::of(value).ok_or_else(|| "an indexed column value is not supported".to_owned())
}

/// The value at a dotted field path of a document, or `None` when it is absent.
pub(crate) fn at<'v>(document: &'v Object, path: &str) -> Option<&'v Value> {
    FieldPath::decode(path).ok()?.within(document)
}

/// A filter expression as the shim serializes it (`runtime/context/expression.ts`).
pub(crate) fn expression(value: &Value) -> Result<Expression, String> {
    let Value::Object(node) = value else {
        return Err("an expression is an object".to_owned());
    };
    let (key, operand) = node.iter().next().ok_or("an empty expression")?;
    let pair = |operand: &Value| -> Result<(Box<Expression>, Box<Expression>), String> {
        match operand {
            Value::Array(items) if items.len() == 2 => Ok((
                Box::new(expression(&items[0])?),
                Box::new(expression(&items[1])?),
            )),
            _ => Err(format!("{key} takes two operands")),
        }
    };
    let list = |operand: &Value| -> Result<Vec<Expression>, String> {
        match operand {
            Value::Array(items) => items.iter().map(expression).collect(),
            _ => Err(format!("{key} takes a list")),
        }
    };
    let comparison = |kind| pair(operand).map(|(l, r)| Expression::Compare(kind, l, r));
    let arithmetic = |kind| pair(operand).map(|(l, r)| Expression::Arithmetic(kind, l, r));
    match key {
        "$eq" => comparison(Comparison::Eq),
        "$neq" => comparison(Comparison::Neq),
        "$lt" => comparison(Comparison::Lt),
        "$lte" => comparison(Comparison::Lte),
        "$gt" => comparison(Comparison::Gt),
        "$gte" => comparison(Comparison::Gte),
        "$add" => arithmetic(Arithmetic::Add),
        "$sub" => arithmetic(Arithmetic::Sub),
        "$mul" => arithmetic(Arithmetic::Mul),
        "$div" => arithmetic(Arithmetic::Div),
        "$mod" => arithmetic(Arithmetic::Mod),
        "$neg" => Ok(Expression::Neg(Box::new(expression(operand)?))),
        "$not" => Ok(Expression::Not(Box::new(expression(operand)?))),
        "$and" => Ok(Expression::And(list(operand)?)),
        "$or" => Ok(Expression::Or(list(operand)?)),
        "$field" => match operand {
            Value::String(path) => FieldPath::decode(path)
                .map(Expression::Field)
                .map_err(|refused| refused.0),
            _ => Err("$field takes a path".to_owned()),
        },
        "$literal" => Ok(Expression::Literal(Some(operand.clone()))),
        "$undefined" => Ok(Expression::Literal(None)),
        _ => Err(format!("no expression {key}")),
    }
}
