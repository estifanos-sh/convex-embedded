//! Documents' fields and filter expressions as the store's queries take them.

use storage::StorageError;
use storage::query::{Arithmetic, Comparison, Expression, FieldPath};
use value::{Object, Value};

/// The value at a dotted field path of a document, or `None` when it is absent.
pub(crate) fn at<'v>(document: &'v Object, path: &str) -> Option<&'v Value> {
    FieldPath::decode(path).ok()?.within(document)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid(message: impl Into<String>) -> StorageError {
    StorageError::Convex(message.into())
}

/// A filter expression as the shim serializes it (`runtime/context/expression.ts`), or as
/// convex-js does (`client/filter.ts`), whose literals a lease carries.
pub(crate) fn expression(value: &Value) -> Result<Expression, StorageError> {
    let Value::Object(node) = value else {
        return Err(invalid("an expression is an object"));
    };
    let (key, operand) = node
        .iter()
        .next()
        .ok_or_else(|| invalid("an empty expression"))?;
    let pair = |operand: &Value| -> Result<(Box<Expression>, Box<Expression>), StorageError> {
        match operand {
            Value::Array(items) if items.len() == 2 => Ok((
                Box::new(expression(&items[0])?),
                Box::new(expression(&items[1])?),
            )),
            _ => Err(invalid(format!("{key} takes two operands"))),
        }
    };
    let list = |operand: &Value| -> Result<Vec<Expression>, StorageError> {
        match operand {
            Value::Array(items) => items.iter().map(expression).collect(),
            _ => Err(invalid(format!("{key} takes a list"))),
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
                .map_err(StorageError::from),
            _ => Err(invalid("$field takes a path")),
        },
        // convex-js serializes an `undefined` operand so, where the shim writes `$undefined`.
        "$literal" => Ok(Expression::Literal(match operand {
            Value::Object(fields) if fields.len() == 1 && fields.get("$undefined").is_some() => {
                None
            }
            _ => Some(operand.clone()),
        })),
        "$undefined" => Ok(Expression::Literal(None)),
        _ => Err(invalid(format!("no expression {key}"))),
    }
}
