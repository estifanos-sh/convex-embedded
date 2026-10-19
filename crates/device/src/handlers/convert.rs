//! Convex values as the store's columns, bounds and filters take them, and as Convex's JSON spells
//! them.

use base64::Engine as _;
use binding::Scalar;
use storage::query::{Arithmetic, Comparison, Expression, FieldPath};
use storage::ColValue;
use value::{Object, Value};

/// The column a value is: a scalar an index can hold. `None` is a field that is absent.
pub(crate) fn col(value: Option<&Value>) -> Result<ColValue, String> {
    Ok(match value {
        None => ColValue::Undefined,
        Some(Value::Null) => ColValue::Null,
        Some(Value::String(text)) => ColValue::Text(text.clone()),
        Some(Value::Float64(number)) => ColValue::Real(*number),
        Some(Value::Int64(number)) => ColValue::Integer(*number),
        Some(Value::Boolean(flag)) => ColValue::Bool(*flag),
        Some(Value::CommitTs) => ColValue::PendingCommitTs,
        Some(_) => return Err("an indexed column value is not supported".to_owned()),
    })
}

/// The wire scalar of a column.
pub(crate) fn scalar(col: &ColValue) -> Scalar {
    match col {
        ColValue::Undefined => Scalar::Undefined,
        ColValue::Null => Scalar::Null,
        ColValue::Text(value) => Scalar::Text {
            value: value.clone(),
        },
        ColValue::Real(value) => Scalar::Real { value: *value },
        ColValue::Integer(value) => Scalar::Int { value: *value },
        ColValue::Bool(value) => Scalar::Bool { value: *value },
        ColValue::PendingCommitTs => Scalar::CommitTs,
    }
}

/// The value at a dotted field path of a document, or `None` when it is absent.
pub(crate) fn at<'v>(document: &'v Object, path: &str) -> Option<&'v Value> {
    FieldPath::decode(path).ok()?.within(document)
}

/// A filter expression as the shim serializes it (`device/context/expression.ts`).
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

fn base64(bytes: [u8; 8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Convex's JSON text of a value (`convexToJson`), its object keys in ascending order.
pub(crate) fn json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Boolean(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Int64(number) => {
            out.push_str("{\"$integer\":\"");
            out.push_str(&base64(number.to_le_bytes()));
            out.push_str("\"}");
        }
        Value::Float64(number) => {
            if number.is_finite() && !(*number == 0.0 && number.is_sign_negative()) {
                out.push_str(&number.to_string());
            } else {
                out.push_str("{\"$float\":\"");
                out.push_str(&base64(number.to_le_bytes()));
                out.push_str("\"}");
            }
        }
        Value::String(text) => text_json(text, out),
        Value::Bytes(bytes) => {
            out.push_str("{\"$bytes\":\"");
            base64::engine::general_purpose::STANDARD.encode_string(bytes, out);
            out.push_str("\"}");
        }
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                json(item, out);
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            for (at, (name, field)) in fields.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                text_json(name, out);
                out.push(':');
                json(field, out);
            }
            out.push('}');
        }
        Value::CommitTs => out.push_str("[\"commitTs\"]"),
    }
}

/// `JSON.stringify` of a string.
pub(crate) fn text_json(text: &str, out: &mut String) {
    out.push('"');
    for char in text.chars() {
        match char {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            char if (char as u32) < 0x20 => {
                out.push_str("\\u00");
                out.extend(
                    [char as u32 >> 4, char as u32 & 15]
                        .into_iter()
                        .filter_map(|digit| char::from_digit(digit, 16)),
                );
            }
            char => out.push(char),
        }
    }
    out.push('"');
}
