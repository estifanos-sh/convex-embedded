//! Convex's filter expression, as `.filter` serializes it (convex-js
//! `server/impl/filter_builder_impl.ts` `serializeExpression`) and convex-backend evaluates it
//! (`crates/common/src/query.rs` `Expression::eval`, at `dfed7320f1a199b6de3781027e0717c87fe625be`):
//! the same operations, the same value order, the same refusals in the same words. The
//! deployment evaluates the same serialized expression in TypeScript
//! (`packages/embedded/src/server/expression.ts`), held equal to this one by parity.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use value::{Object, Value};

use crate::StorageError;

/// A refusal in Convex's words: a malformed field path, or an evaluation Convex refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub message: String,
    /// A bound Convex imposes, refused as `limitExceeded` rather than as a malformed argument.
    pub exceeded: bool,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<Refused> for StorageError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(refused: Refused) -> Self {
        if refused.exceeded {
            Self::Exceeded(refused.message)
        } else {
            Self::Convex(refused.message)
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(message: String) -> Refused {
    Refused {
        message,
        exceeded: false,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn exceeded(message: String) -> Refused {
    Refused {
        message,
        exceeded: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

impl Arithmetic {
    /// The verb Convex's refusals name the operation by.
    const fn verb(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Sub => "subtract",
            Self::Mul => "multiply",
            Self::Div => "divide",
            Self::Mod => "mod",
        }
    }

    fn integers(self, left: i64, right: i64) -> Option<i64> {
        match self {
            Self::Add => left.checked_add(right),
            Self::Sub => left.checked_sub(right),
            Self::Mul => left.checked_mul(right),
            Self::Div => left.checked_div(right),
            Self::Mod => left.checked_rem(right),
        }
    }

    fn floats(self, left: f64, right: f64) -> f64 {
        match self {
            Self::Add => left + right,
            Self::Sub => left - right,
            Self::Mul => left * right,
            Self::Div => left / right,
            Self::Mod => left % right,
        }
    }
}

/// A dotted path of identifiers into a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldPath(Vec<String>);

impl FieldPath {
    /// Convex's `FieldPath::from_str`: the path trimmed of dots, each segment a field name that is
    /// also an identifier.
    pub fn decode(path: &str) -> Result<Self, Refused> {
        let trimmed = path.trim_matches('.');
        if trimmed.is_empty() {
            return Err(refused(format!("Empty path {path}")));
        }
        trimmed
            .split('.')
            .map(|segment| {
                field_name(segment)?;
                identifier(segment)?;
                Ok(segment.to_owned())
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    #[must_use]
    pub fn segments(&self) -> &[String] {
        &self.0
    }

    /// The top-level field the path starts at.
    #[must_use]
    pub fn root(&self) -> &str {
        self.0.first().map_or_default(String::as_str)
    }

    /// The value at the path in `fields`, `None` where a step is missing or not an object.
    #[must_use]
    pub fn within<'v>(&self, fields: &'v Object) -> Option<&'v Value> {
        let (first, rest) = self.0.split_first()?;
        let mut current = fields.get(first)?;
        for segment in rest {
            let Value::Object(object) = current else {
                return None;
            };
            current = object.get(segment)?;
        }
        Some(current)
    }
}

fn field_name(name: &str) -> Result<(), Refused> {
    if name.starts_with('$') {
        return Err(refused(format!(
            "Field name {name} starts with '$', which is reserved."
        )));
    }
    if let Some(c) = name.chars().find(|c| !c.is_ascii() || c.is_ascii_control()) {
        return Err(refused(format!(
            "Field name {name} has invalid character {c:?}: Field names can only contain \
             non-control ASCII characters"
        )));
    }
    if name.len() > value::Limits::FIELD_NAME_LENGTH {
        return Err(exceeded(format!(
            "Field name is too long ({} > maximum {})",
            name.len(),
            value::Limits::FIELD_NAME_LENGTH
        )));
    }
    Ok(())
}

fn identifier(name: &str) -> Result<(), Refused> {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        Some(c) => {
            return Err(refused(format!(
                "Invalid first character {c:?} in {name}: Identifiers must start with an \
                 alphabetic character or underscore"
            )));
        }
        None => return Err(refused("Identifier cannot be empty".to_owned())),
    }
    if let Some(c) = chars.find(|c| !c.is_ascii_alphanumeric() && *c != '_') {
        return Err(refused(format!(
            "Identifier {name} has invalid character {c:?}: Identifiers can only contain \
             alphanumeric characters or underscores"
        )));
    }
    if name.len() > value::Limits::IDENTIFIER_LENGTH {
        return Err(refused(format!(
            "Identifier is too long ({} > maximum {})",
            name.len(),
            value::Limits::IDENTIFIER_LENGTH
        )));
    }
    if name.chars().all(|c| c == '_') {
        return Err(refused(format!(
            "Identifier {name} cannot have exclusively underscores"
        )));
    }
    Ok(())
}

/// A document a filter reads: the fields `path` names.
pub trait Environ {
    fn field(&self, path: &FieldPath) -> Option<&Value>;
}

impl Environ for Object {
    fn field(&self, path: &FieldPath) -> Option<&Value> {
        path.within(self)
    }
}

/// One filter expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expression {
    Compare(Comparison, Box<Expression>, Box<Expression>),
    Arithmetic(Arithmetic, Box<Expression>, Box<Expression>),
    Neg(Box<Expression>),
    Not(Box<Expression>),
    And(Vec<Expression>),
    Or(Vec<Expression>),
    Field(FieldPath),
    /// A literal, `None` for `undefined`.
    Literal(Option<Value>),
}

type Evaluated<'v> = Option<Cow<'v, Value>>;

impl Expression {
    /// Whether `environ` passes the filter: the expression must evaluate to a boolean.
    pub fn passes(&self, environ: &dyn Environ) -> Result<bool, Refused> {
        boolean(self.eval(environ)?.as_deref())
    }

    /// Every field path the expression reads, in the order it names them.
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

    /// convex-backend `Expression::eval`.
    pub fn eval<'v>(&'v self, environ: &'v dyn Environ) -> Result<Evaluated<'v>, Refused> {
        Ok(match self {
            Self::Field(path) => environ.field(path).map(Cow::Borrowed),
            Self::Literal(value) => value.as_ref().map(Cow::Borrowed),
            Self::Compare(comparison, left, right) => {
                let order = compare(
                    left.eval(environ)?.as_deref(),
                    right.eval(environ)?.as_deref(),
                );
                Some(Cow::Owned(Value::Boolean(match comparison {
                    Comparison::Eq => order.is_eq(),
                    Comparison::Neq => order.is_ne(),
                    Comparison::Lt => order.is_lt(),
                    Comparison::Lte => order.is_le(),
                    Comparison::Gt => order.is_gt(),
                    Comparison::Gte => order.is_ge(),
                })))
            }
            Self::Arithmetic(operation, left, right) => {
                let left = left.eval(environ)?;
                let right = right.eval(environ)?;
                Some(Cow::Owned(arithmetic(
                    *operation,
                    left.as_deref(),
                    right.as_deref(),
                )?))
            }
            Self::Neg(inner) => {
                let value = inner.eval(environ)?;
                Some(Cow::Owned(match value.as_deref() {
                    Some(Value::Int64(x)) => Value::Int64(x.checked_neg().ok_or_else(|| {
                        refused(format!(
                            "Cannot negate {x}: the result is out of range for Int64"
                        ))
                    })?),
                    Some(Value::Float64(x)) => float(-*x),
                    other => {
                        return Err(refused(format!(
                            "Cannot negate {} (type {})",
                            Shown(other),
                            type_name(other)
                        )));
                    }
                }))
            }
            Self::And(terms) => {
                for term in terms {
                    if !boolean(term.eval(environ)?.as_deref())? {
                        return Ok(Some(Cow::Owned(Value::Boolean(false))));
                    }
                }
                Some(Cow::Owned(Value::Boolean(true)))
            }
            Self::Or(terms) => {
                for term in terms {
                    if boolean(term.eval(environ)?.as_deref())? {
                        return Ok(Some(Cow::Owned(Value::Boolean(true))));
                    }
                }
                Some(Cow::Owned(Value::Boolean(false)))
            }
            Self::Not(inner) => Some(Cow::Owned(Value::Boolean(!boolean(
                inner.eval(environ)?.as_deref(),
            )?))),
        })
    }
}

fn arithmetic(
    operation: Arithmetic,
    left: Option<&Value>,
    right: Option<&Value>,
) -> Result<Value, Refused> {
    match (left, right) {
        (Some(Value::Int64(l)), Some(Value::Int64(r))) => {
            operation.integers(*l, *r).map(Value::Int64).ok_or_else(|| {
                let verb = operation.verb();
                refused(if *r == 0 {
                    format!("Cannot {verb} {l} by zero")
                } else {
                    format!("Cannot {verb} {l} and {r}: the result is out of range for Int64")
                })
            })
        }
        (Some(Value::Float64(l)), Some(Value::Float64(r))) => Ok(float(operation.floats(*l, *r))),
        _ => Err(refused(format!(
            "Cannot {} {} (type {}) and {} (type {})",
            operation.verb(),
            Shown(left),
            type_name(left),
            Shown(right),
            type_name(right)
        ))),
    }
}

/// A float an operation made, every NaN the one a value holds: a NaN's sign is the platform's,
/// on the deployment as on a device, so no comparison may depend on it.
fn float(value: f64) -> Value {
    Value::Float64(if value.is_nan() { f64::NAN } else { value })
}

/// convex-backend `MaybeValue::into_boolean`.
fn boolean(value: Option<&Value>) -> Result<bool, Refused> {
    match value {
        Some(Value::Boolean(b)) => Ok(*b),
        other => Err(refused(format!(
            "Cannot use value {} (type {}) as a Boolean",
            Shown(other),
            type_name(other)
        ))),
    }
}

/// convex-backend `ConvexValue::type_name`, `undefined` for a missing value.
fn type_name(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "Null",
        Some(Value::Int64(_) | Value::CommitTs) => "Int64",
        Some(Value::Float64(_)) => "Float64",
        Some(Value::Boolean(_)) => "Boolean",
        Some(Value::String(_)) => "String",
        Some(Value::Bytes(_)) => "Bytes",
        Some(Value::Array(_)) => "Array",
        Some(Value::Object(_)) => "Object",
    }
}

/// The order an index sorts values in (convex-backend `value/src/sorting.rs`): a missing value
/// first, then null, integers, floats (IEEE total order), booleans, strings and bytes bytewise,
/// arrays and objects element by element, a shorter prefix first. A pending commit timestamp is
/// the largest integer, as convex-backend's pre-commit view holds it (`value/src/pending.rs`,
/// `MAX_COMMIT_TS`) and the store keys it.
#[must_use]
pub fn compare(left: Option<&Value>, right: Option<&Value>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => order(left, right),
    }
}

fn rank(value: &Value) -> u8 {
    match value {
        Value::Null => 1,
        Value::Int64(_) | Value::CommitTs => 2,
        Value::Float64(_) => 3,
        Value::Boolean(_) => 4,
        Value::String(_) => 5,
        Value::Bytes(_) => 6,
        Value::Array(_) => 7,
        Value::Object(_) => 10,
    }
}

fn order(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Int64(l), Value::Int64(r)) => l.cmp(r),
        (Value::CommitTs, Value::CommitTs) => Ordering::Equal,
        (Value::CommitTs, Value::Int64(r)) => i64::MAX.cmp(r),
        (Value::Int64(l), Value::CommitTs) => l.cmp(&i64::MAX),
        (Value::Float64(l), Value::Float64(r)) => l.total_cmp(r),
        (Value::Boolean(l), Value::Boolean(r)) => l.cmp(r),
        (Value::String(l), Value::String(r)) => l.as_bytes().cmp(r.as_bytes()),
        (Value::Bytes(l), Value::Bytes(r)) => l.cmp(r),
        (Value::Array(l), Value::Array(r)) => l
            .iter()
            .zip(r)
            .map(|(l, r)| order(l, r))
            .find(|order| order.is_ne())
            .unwrap_or_else(|| l.len().cmp(&r.len())),
        (Value::Object(l), Value::Object(r)) => l
            .iter()
            .zip(r.iter())
            .map(|((lk, lv), (rk, rv))| {
                lk.as_bytes().cmp(rk.as_bytes()).then_with(|| order(lv, rv))
            })
            .find(|order| order.is_ne())
            .unwrap_or_else(|| l.len().cmp(&r.len())),
        _ => rank(left).cmp(&rank(right)),
    }
}

/// A value as convex-backend's `Display` writes it into a refusal.
struct Shown<'v>(Option<&'v Value>);

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            None => f.write_str("undefined"),
            Some(value) => show(value, f),
        }
    }
}

#[expect(
    clippy::use_debug,
    reason = "convex-backend's Display writes floats, strings and bytes with Debug, and a refusal keeps its words"
)]
fn show(value: &Value, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match value {
        Value::Null => f.write_str("null"),
        Value::Int64(n) => write!(f, "{n}"),
        Value::CommitTs => write!(f, "{}", i64::MAX),
        Value::Float64(n) => write!(f, "{n:?}"),
        Value::Boolean(b) => write!(f, "{b}"),
        Value::String(s) => write!(f, "{s:?}"),
        Value::Bytes(b) => write!(f, "b{:?}", STANDARD.encode(b)),
        Value::Array(items) => {
            f.write_str("[")?;
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    f.write_str(", ")?;
                }
                show(item, f)?;
            }
            f.write_str("]")
        }
        Value::Object(fields) => {
            f.write_str("{")?;
            for (at, (name, item)) in fields.iter().enumerate() {
                if at > 0 {
                    f.write_str(", ")?;
                }
                write!(f, "{name}: ")?;
                show(item, f)?;
            }
            f.write_str("}")
        }
    }
}
