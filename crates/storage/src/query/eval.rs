//! docs/engineering/shape.yaml, Filter

use std::borrow::Cow;
use std::cmp::Ordering;

use value::{Object, Value};

use super::order::Ranked;
use super::{FieldPath, Refused, compare};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
}

impl Comparison {
    fn holds(self, order: Ordering) -> bool {
        let test: fn(Ordering) -> bool = match self {
            Self::Eq => Ordering::is_eq,
            Self::Neq => Ordering::is_ne,
            Self::Lt => Ordering::is_lt,
            Self::Lte => Ordering::is_le,
            Self::Gt => Ordering::is_gt,
            Self::Gte => Ordering::is_ge,
        };
        test(order)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

struct Operator {
    verb: &'static str,
    integers: fn(i64, i64) -> Option<i64>,
    floats: fn(f64, f64) -> f64,
}

impl Arithmetic {
    const fn operator(self) -> Operator {
        type Integers = fn(i64, i64) -> Option<i64>;
        type Floats = fn(f64, f64) -> f64;
        let (verb, integers, floats): (_, Integers, Floats) = match self {
            Self::Add => ("add", i64::checked_add, std::ops::Add::add),
            Self::Sub => ("subtract", i64::checked_sub, std::ops::Sub::sub),
            Self::Mul => ("multiply", i64::checked_mul, std::ops::Mul::mul),
            Self::Div => ("divide", i64::checked_div, std::ops::Div::div),
            Self::Mod => ("mod", i64::checked_rem, std::ops::Rem::rem),
        };
        Operator {
            verb,
            integers,
            floats,
        }
    }

    fn apply(self, left: Option<&Value>, right: Option<&Value>) -> Result<Value, Refused> {
        let operator = self.operator();
        let verb = operator.verb;
        match (left, right) {
            (Some(&Value::Int64(left)), Some(&Value::Int64(right))) => {
                (operator.integers)(left, right)
                    .map(Value::Int64)
                    .ok_or_else(|| {
                        Refused::new(if right == 0 {
                            format!("Cannot {verb} {left} by zero")
                        } else {
                            format!(
                                "Cannot {verb} {left} and {right}: the result is out of range \
                                 for Int64"
                            )
                        })
                    })
            }
            (Some(&Value::Float64(left)), Some(&Value::Float64(right))) => {
                Ok(float((operator.floats)(left, right)))
            }
            _ => Err(Refused::new(format!(
                "Cannot {verb} {} (type {}) and {} (type {})",
                shown(left),
                type_name(left),
                shown(right),
                type_name(right)
            ))),
        }
    }
}

pub trait Environ {
    fn field(&self, path: &FieldPath) -> Option<&Value>;
}

impl Environ for Object {
    fn field(&self, path: &FieldPath) -> Option<&Value> {
        path.within(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    Compare(Comparison, Box<Expression>, Box<Expression>),
    Arithmetic(Arithmetic, Box<Expression>, Box<Expression>),
    Neg(Box<Expression>),
    Not(Box<Expression>),
    And(Vec<Expression>),
    Or(Vec<Expression>),
    Field(FieldPath),
    Literal(Option<Value>),
}

type Evaluated<'v> = Option<Cow<'v, Value>>;

impl Expression {
    pub fn passes(&self, environ: &dyn Environ) -> Result<bool, Refused> {
        match self.eval(environ)?.as_deref() {
            Some(Value::Boolean(held)) => Ok(*held),
            other => Err(Refused::new(format!(
                "Cannot use value {} (type {}) as a Boolean",
                shown(other),
                type_name(other)
            ))),
        }
    }

    pub fn fields<'e>(&'e self, out: &mut Vec<&'e FieldPath>) {
        match self {
            Self::Compare(_, left, right) | Self::Arithmetic(_, left, right) => {
                left.fields(out);
                right.fields(out);
            }
            Self::Neg(inner) | Self::Not(inner) => inner.fields(out),
            Self::And(terms) | Self::Or(terms) => {
                for term in terms {
                    term.fields(out);
                }
            }
            Self::Field(path) => out.push(path),
            Self::Literal(_) => {}
        }
    }

    pub fn eval<'v>(&'v self, environ: &'v dyn Environ) -> Result<Evaluated<'v>, Refused> {
        let made = match self {
            Self::Field(path) => return Ok(environ.field(path).map(Cow::Borrowed)),
            Self::Literal(value) => return Ok(value.as_ref().map(Cow::Borrowed)),
            Self::Compare(comparison, left, right) => {
                let (left, right) = (left.eval(environ)?, right.eval(environ)?);
                Value::Boolean(comparison.holds(compare(left.as_deref(), right.as_deref())))
            }
            Self::Arithmetic(operation, left, right) => {
                let (left, right) = (left.eval(environ)?, right.eval(environ)?);
                operation.apply(left.as_deref(), right.as_deref())?
            }
            Self::Neg(inner) => negated(inner.eval(environ)?.as_deref())?,
            Self::Not(inner) => Value::Boolean(!inner.passes(environ)?),
            Self::And(terms) => Value::Boolean(Self::junction(terms, environ, false)?),
            Self::Or(terms) => Value::Boolean(Self::junction(terms, environ, true)?),
        };
        Ok(Some(Cow::Owned(made)))
    }

    pub(super) fn junction(
        terms: &[Self],
        environ: &dyn Environ,
        decides: bool,
    ) -> Result<bool, Refused> {
        for term in terms {
            if term.passes(environ)? == decides {
                return Ok(decides);
            }
        }
        Ok(!decides)
    }
}

fn negated(value: Option<&Value>) -> Result<Value, Refused> {
    match value {
        Some(&Value::Int64(held)) => held.checked_neg().map(Value::Int64).ok_or_else(|| {
            Refused::new(format!(
                "Cannot negate {held}: the result is out of range for Int64"
            ))
        }),
        Some(&Value::Float64(held)) => Ok(float(-held)),
        other => Err(Refused::new(format!(
            "Cannot negate {} (type {})",
            shown(other),
            type_name(other)
        ))),
    }
}

fn float(value: f64) -> Value {
    Value::Float64(if value.is_nan() { f64::NAN } else { value })
}

fn type_name(value: Option<&Value>) -> &'static str {
    value.map_or("undefined", |value| Ranked::kind(value).1)
}

fn shown(value: Option<&Value>) -> Cow<'static, str> {
    value.map_or(Cow::Borrowed("undefined"), |value| {
        Cow::Owned(value.to_string())
    })
}
