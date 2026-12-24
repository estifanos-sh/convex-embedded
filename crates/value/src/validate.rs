use std::cell::Cell;
use std::fmt;

use crate::{Hosted, Minted, Object, Value};

/// docs/spec/runtime/schema.yaml, Checked
pub struct Validator {
    root: Node,
}

enum Node {
    Any,
    String,
    Number,
    Bigint,
    CommitTs,
    Boolean,
    Bytes,
    Null,
    /// docs/spec/runtime/schema.yaml, Checked
    Function(Box<str>),
    Id(Box<str>),
    Literal(Literal),
    Array(Box<Node>),
    /// docs/spec/runtime/schema.yaml, Checked
    Object(Box<[Field]>),
    Record(Box<(Node, Node)>),
    Union(Box<[Node]>),
    /// docs/spec/runtime/schema.yaml, Checked
    Unknown,
}

struct Field {
    name: Box<str>,
    optional: bool,
    node: Node,
}

enum Literal {
    Number(f64),
    String(Box<str>),
    Boolean(bool),
    Null,
    Int64(i64),
    /// docs/spec/runtime/schema.yaml, Checked
    Never,
}

/// docs/spec/runtime/schema.yaml, Checked
#[derive(Clone, Copy)]
enum Step<'a> {
    Field(&'a str),
    Item(usize),
    Keys,
    Values,
}

/// docs/spec/runtime/schema.yaml, Checked
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owned {
    Own,
    Other(String),
    Nowhere,
}

/// docs/spec/runtime/schema.yaml, Checked
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub words: String,
    /// docs/spec/storage/migration.md, Failure
    pub field: String,
}

impl Mismatch {
    /// docs/spec/runtime/schema.yaml, Checked
    #[must_use]
    pub fn argument(&self) -> String {
        format!("ArgumentValidationError: {}", self.words)
    }

    /// docs/spec/runtime/schema.yaml, Checked
    #[must_use]
    pub fn returned(&self) -> String {
        format!("ReturnsValidationError: {}", self.words)
    }

    /// docs/spec/runtime/schema.yaml, Checked
    #[must_use]
    pub fn document(&self, table: &str) -> String {
        format!(
            "Failed to insert or update a document in table \"{table}\" because it does not match the schema: {}",
            self.words
        )
    }
}

impl Validator {
    /// docs/spec/runtime/schema.yaml, Checked
    #[must_use]
    pub fn compile(document: &Value, absent: &[&str]) -> Self {
        let mut root = Self::node(document);
        for path in absent {
            root.optional(path);
        }
        Self { root }
    }

    fn node(validator: &Value) -> Node {
        let text = |name: &str| validator.get(name).and_then(Value::as_str).unwrap_or("");
        match text("type") {
            "any" => Node::Any,
            "string" => Node::String,
            "number" => Node::Number,
            "bigint" => Node::Bigint,
            "commitTs" => Node::CommitTs,
            "boolean" => Node::Boolean,
            "bytes" => Node::Bytes,
            "null" => Node::Null,
            "function" => Node::Function(Self::function(validator).into()),
            "id" => Node::Id(text("tableName").into()),
            "literal" => Node::Literal(validator.get("value").map_or(Literal::Never, Literal::of)),
            "array" => Node::Array(Box::new(
                validator.get("value").map_or(Node::Unknown, Self::node),
            )),
            "object" => {
                let mut fields: Vec<Field> = validator
                    .get("value")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(Object::iter)
                    .map(|(name, field)| Field {
                        name: name.into(),
                        optional: field.get("optional").and_then(Value::as_bool) == Some(true),
                        node: field.get("fieldType").map_or(Node::Unknown, Self::node),
                    })
                    .collect();
                fields.sort_by(|left, right| left.name.cmp(&right.name));
                Node::Object(fields.into())
            }
            "record" => Node::Record(Box::new((
                validator.get("keys").map_or(Node::Unknown, Self::node),
                validator
                    .get("values")
                    .and_then(|values| values.get("fieldType"))
                    .map_or(Node::Unknown, Self::node),
            ))),
            "union" => Node::Union(
                validator
                    .get("value")
                    .and_then(Value::as_array)
                    .unwrap_or(&[])
                    .iter()
                    .map(Self::node)
                    .collect(),
            ),
            _ => Node::Unknown,
        }
    }

    /// docs/spec/runtime/schema.yaml, Checked
    fn function(validator: &Value) -> String {
        let kind = validator.get("fnType").and_then(Value::as_str);
        let typed = |name: &str| {
            let given = validator
                .get(name)
                .filter(|given| !matches!(given, Value::Null))?;
            Some(format!("{name}: {}", Self::node(given)))
        };
        let given: Vec<String> = [
            kind.map(|kind| format!("fnType: \"{kind}\"")),
            typed("args"),
            typed("returns"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if given.is_empty() {
            "v.function()".to_owned()
        } else {
            format!("v.function({{ {} }})", given.join(", "))
        }
    }

    /// docs/spec/runtime/schema.yaml, Checked
    pub fn refusal<E>(
        &self,
        value: &Value,
        owned: &dyn Fn(&str, u32) -> Result<Owned, E>,
    ) -> Result<Option<Mismatch>, E> {
        let failed = Cell::new(None);
        let refusal = self.checked(value, &|table, number| match failed.take() {
            Some(error) => {
                failed.set(Some(error));
                Owned::Own
            }
            None => owned(table, number).unwrap_or_else(|error| {
                failed.set(Some(error));
                Owned::Own
            }),
        });
        failed.into_inner().map_or(Ok(refusal), Err)
    }

    /// docs/spec/storage/migration.md, Widened
    #[must_use]
    pub fn covers(&self, earlier: &Self) -> bool {
        self.root.covers(&earlier.root)
    }

    #[inline(never)]
    fn checked(&self, value: &Value, owned: &dyn Fn(&str, u32) -> Owned) -> Option<Mismatch> {
        let mut check = Check {
            steps: Vec::new(),
            silent: 0,
            field: None,
            owned,
        };
        let words = check.value(value, &self.root)?;
        Some(Mismatch {
            words,
            field: check.field.unwrap_or_default(),
        })
    }
}

impl Node {
    /// docs/spec/storage/migration.md, Widened
    fn covers(&self, earlier: &Self) -> bool {
        match (self, earlier) {
            (Self::Any, _)
            | (Self::String, Self::String | Self::Literal(Literal::String(_)))
            | (Self::Number, Self::Number | Self::Literal(Literal::Number(_)))
            | (Self::Boolean, Self::Boolean | Self::Literal(Literal::Boolean(_)))
            | (Self::Null, Self::Null | Self::Literal(Literal::Null))
            | (Self::Bigint, Self::Bigint)
            | (Self::CommitTs, Self::CommitTs)
            | (Self::Bytes, Self::Bytes) => true,
            (_, Self::Union(members)) => members.iter().all(|member| self.covers(member)),
            (Self::Union(members), _) => members.iter().any(|member| member.covers(earlier)),
            (Self::Id(table), Self::Id(held)) => table == held,
            (Self::Function(shape), Self::Function(held)) => shape == held,
            (Self::Literal(literal), Self::Literal(held)) => literal.same(held),
            (Self::Array(item), Self::Array(held)) => item.covers(held),
            (Self::Record(entry), Self::Record(held)) => {
                entry.0.covers(&held.0) && entry.1.covers(&held.1)
            }
            (Self::Object(fields), Self::Object(held)) => {
                let named = |fields: &'_ [Field], name: &str| {
                    fields
                        .binary_search_by(|field| (*field.name).cmp(name))
                        .ok()
                };
                held.iter().all(|was| {
                    named(fields, &was.name)
                        .and_then(|at| fields.get(at))
                        .is_some_and(|field| {
                            (field.optional || !was.optional) && field.node.covers(&was.node)
                        })
                }) && fields
                    .iter()
                    .all(|field| field.optional || named(held, &field.name).is_some())
            }
            _ => false,
        }
    }

    /// docs/spec/runtime/schema.yaml, Checked
    fn optional(&mut self, path: &str) {
        let Self::Object(fields) = self else {
            return;
        };
        let (head, rest) = path
            .split_once('.')
            .map_or((path, None), |(head, rest)| (head, Some(rest)));
        let Some(field) = fields.iter_mut().find(|field| &*field.name == head) else {
            return;
        };
        match rest {
            None => field.optional = true,
            Some(rest) => field.node.optional(rest),
        }
    }
}

/// docs/spec/runtime/schema.yaml, Checked
impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any | Self::Unknown => f.write_str("v.any()"),
            Self::String => f.write_str("v.string()"),
            Self::Number => f.write_str("v.float64()"),
            Self::Bigint => f.write_str("v.int64()"),
            Self::CommitTs => f.write_str("v.commitTs()"),
            Self::Boolean => f.write_str("v.boolean()"),
            Self::Bytes => f.write_str("v.bytes()"),
            Self::Null => f.write_str("v.null()"),
            Self::Function(words) => f.write_str(words),
            Self::Id(table) => write!(f, "v.id(\"{table}\")"),
            Self::Literal(literal) => write!(f, "v.literal({literal})"),
            Self::Array(item) => write!(f, "v.array({item})"),
            Self::Record(pair) => write!(f, "v.record({}, {})", pair.0, pair.1),
            Self::Object(fields) => {
                f.write_str("v.object({")?;
                for (at, field) in fields.iter().enumerate() {
                    f.write_str(if at > 0 { ", " } else { "" })?;
                    if field.optional {
                        write!(f, "{}: v.optional({})", field.name, field.node)?;
                    } else {
                        write!(f, "{}: {}", field.name, field.node)?;
                    }
                }
                f.write_str("})")
            }
            Self::Union(members) => {
                f.write_str("v.union(")?;
                for (at, member) in members.iter().enumerate() {
                    f.write_str(if at > 0 { ", " } else { "" })?;
                    write!(f, "{member}")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// docs/spec/runtime/schema.yaml, Checked
impl fmt::Display for Literal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => match serde_json::Number::from_f64(*number) {
                Some(number) => write!(f, "{number}"),
                None => f.write_str("<number>"),
            },
            Self::String(text) => write!(f, "{}", serde_json::Value::from(&**text)),
            Self::Boolean(value) => write!(f, "{value}"),
            Self::Null | Self::Never => f.write_str("null"),
            Self::Int64(_) => f.write_str("<bigint>"),
        }
    }
}

impl Literal {
    fn of(literal: &Value) -> Self {
        match literal {
            Value::Float64(number) => Self::Number(*number),
            Value::String(text) => Self::String(text.as_str().into()),
            Value::Boolean(value) => Self::Boolean(*value),
            Value::Null => Self::Null,
            Value::Object(fields) if fields.len() == 1 => {
                let tagged = |tag| fields.get(tag).and_then(Value::as_str).and_then(eight);
                tagged("$integer")
                    .map(|bytes| Self::Int64(i64::from_le_bytes(bytes)))
                    .or_else(|| {
                        tagged("$float").map(|bytes| Self::Number(f64::from_le_bytes(bytes)))
                    })
                    .unwrap_or(Self::Never)
            }
            _ => Self::Never,
        }
    }

    /// docs/spec/storage/migration.md, Widened
    fn same(&self, held: &Self) -> bool {
        match (self, held) {
            (Self::Number(left), Self::Number(right)) => left.to_bits() == right.to_bits(),
            (Self::String(left), Self::String(right)) => left == right,
            (Self::Boolean(left), Self::Boolean(right)) => left == right,
            (Self::Int64(left), Self::Int64(right)) => left == right,
            (Self::Null, Self::Null) => true,
            _ => false,
        }
    }

    /// docs/spec/runtime/schema.yaml, Checked
    fn holds(&self, value: &Value) -> bool {
        match (self, value) {
            (Self::Number(left), Value::Float64(right)) => {
                (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
            }
            (Self::String(left), Value::String(right)) => **left == **right,
            (Self::Boolean(left), Value::Boolean(right)) => left == right,
            (Self::Null, Value::Null) => true,
            (Self::Int64(left), Value::Int64(right)) => left == right,
            (Self::Int64(left), Value::CommitTs) => *left == i64::MAX,
            _ => false,
        }
    }
}

/// docs/spec/runtime/schema.yaml, Checked
struct Check<'a> {
    steps: Vec<Step<'a>>,
    /// docs/spec/runtime/schema.yaml, Checked
    silent: usize,
    field: Option<String>,
    owned: &'a dyn Fn(&str, u32) -> Owned,
}

impl<'a> Check<'a> {
    fn named(&self) -> Vec<&str> {
        self.steps
            .iter()
            .map_while(|step| match step {
                Step::Field(name) => Some(*name),
                _ => None,
            })
            .collect()
    }

    /// docs/spec/runtime/schema.yaml, Checked
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(&mut self, words: impl FnOnce(&str) -> String) -> String {
        if self.silent > 0 {
            return String::new();
        }
        if self.field.is_none() {
            self.field = Some(self.named().join("."));
        }
        let mut path = String::new();
        for step in &self.steps {
            path.push_str(if path.is_empty() { "Path: " } else { "" });
            match step {
                Step::Field(name) => {
                    path.push('.');
                    path.push_str(name);
                }
                Step::Item(index) => {
                    path.push('[');
                    path.push_str(&index.to_string());
                    path.push(']');
                }
                Step::Keys => path.push_str(".keys()"),
                Step::Values => path.push_str(".values()"),
            }
        }
        words(&path)
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn wrong(&mut self, value: &Value, node: &Node) -> String {
        self.refused(|path| {
            format!("Value does not match validator.\n{path}\nValue: {value}\nValidator: {node}")
        })
    }

    fn under(&mut self, step: Step<'a>, value: &Value, node: &'a Node) -> Option<String> {
        self.steps.push(step);
        let refused = self.value(value, node);
        self.steps.pop();
        refused
    }

    /// docs/spec/runtime/schema.yaml, Checked
    fn value(&mut self, value: &Value, node: &'a Node) -> Option<String> {
        match (node, value) {
            (Node::Union(members), _) => {
                if let [only] = &**members {
                    return self.value(value, only);
                }
                self.silent += 1;
                let held = members
                    .iter()
                    .any(|member| self.value(value, member).is_none());
                self.silent -= 1;
                if held {
                    return None;
                }
                Some(self.wrong(value, node))
            }
            (Node::Array(item), Value::Array(items)) => items
                .iter()
                .enumerate()
                .find_map(|(index, entry)| self.under(Step::Item(index), entry, item)),
            (Node::Object(fields), Value::Object(object)) => self.object(object, fields, node),
            (Node::Record(pair), Value::Object(object)) => self.record(object, &pair.0, &pair.1),
            (Node::Any | Node::Unknown, _)
            | (Node::String, Value::String(_))
            | (Node::Number, Value::Float64(_))
            // docs/spec/runtime/schema.yaml, Checked
            | (Node::Bigint | Node::CommitTs, Value::Int64(_) | Value::CommitTs)
            | (Node::Boolean, Value::Boolean(_))
            | (Node::Bytes, Value::Bytes(_))
            | (Node::Null, Value::Null) => None,
            (Node::Id(table), Value::String(text)) => {
                let owned = match Minted::decode(text) {
                    Some(minted) if minted.table == &**table => Owned::Own,
                    Some(minted) => Owned::Other(minted.table.to_owned()),
                    None => Hosted::decode(text)
                        .map_or(Owned::Nowhere, |id| (self.owned)(table, id.table)),
                };
                match owned {
                    Owned::Own => None,
                    Owned::Nowhere => Some(self.wrong(value, node)),
                    Owned::Other(found) => {
                        Some(self.refused(|path| crossed(path, table, &found, text)))
                    }
                }
            }
            (Node::Function(_), Value::String(text)) if handle(text) => None,
            (Node::Literal(literal), _) => {
                if literal.holds(value) {
                    return None;
                }
                Some(self.refused(|path| {
                    format!("`{value}` does not match literal validator `{node}`.{path}")
                }))
            }
            _ => Some(self.wrong(value, node)),
        }
    }

    fn object(&mut self, object: &Object, fields: &'a [Field], node: &'a Node) -> Option<String> {
        let mut entries = object.iter().peekable();
        let mut extra = None;
        for field in fields {
            while let Some((key, _)) = entries.next_if(|(key, _)| *key < &*field.name) {
                extra.get_or_insert(key);
            }
            match entries.next_if(|(key, _)| *key == &*field.name) {
                Some((_, entry)) => {
                    let refused = self.under(Step::Field(&field.name), entry, &field.node);
                    if refused.is_some() {
                        return refused;
                    }
                }
                None if field.optional => {}
                None => {
                    return Some(self.fields(&field.name, missing, object, node));
                }
            }
        }
        let key = extra.or_else(|| entries.next().map(|(key, _)| key))?;
        Some(self.fields(key, surplus, object, node))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn fields(
        &mut self,
        field: &str,
        what: fn(&str) -> String,
        object: &Object,
        node: &Node,
    ) -> String {
        if self.silent > 0 {
            return String::new();
        }
        let mut named = self.named();
        named.push(field);
        self.field = Some(named.join("."));
        let what = what(field);
        self.refused(|path| format!("{what}\n{path}\nObject: {object}\nValidator: {node}"))
    }

    fn record(&mut self, object: &Object, keys: &'a Node, values: &'a Node) -> Option<String> {
        object.iter().find_map(|(key, entry)| {
            let refused = match keys {
                Node::String | Node::Any => None,
                _ => self.under(Step::Keys, &Value::String(key.to_owned()), keys),
            };
            refused.or_else(|| self.under(Step::Values, entry, values))
        })
    }
}

fn missing(field: &str) -> String {
    format!(
        "Object is missing the required field `{field}`. Consider wrapping the field validator in `v.optional(...)` if this is expected."
    )
}

fn surplus(field: &str) -> String {
    format!("Object contains extra field `{field}` that is not in the validator.")
}

/// docs/spec/runtime/schema.yaml, Checked
fn handle(text: &str) -> bool {
    text.strip_prefix("function://")
        .and_then(|suffix| suffix.split('#').next())
        .and_then(Hosted::decode)
        .is_some()
}

/// docs/spec/runtime/schema.yaml, Checked
#[cold]
#[optimize(size)]
#[inline(never)]
fn crossed(path: &str, table: &str, found: &str, text: &str) -> String {
    let found = if found.starts_with('_') {
        "a system table".to_owned()
    } else {
        format!("table `{found}`")
    };
    format!(
        "Found ID \"{text}\" from {found}, which does not match the table name in validator `v.id(\"{table}\")`.{path}"
    )
}

/// docs/spec/runtime/schema.yaml, Checked
fn eight(base64: &str) -> Option<[u8; 8]> {
    let mut bits: u32 = 0;
    let mut held = 0;
    let mut bytes = [0u8; 8];
    let mut filled = 0;
    for ch in base64.bytes() {
        let digit = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = ((bits << 6) | u32::from(digit)) & 0xffff;
        held += 6;
        if held >= 8 {
            held -= 8;
            *bytes.get_mut(filled)? = u8::try_from((bits >> held) & 0xff).ok()?;
            filled += 1;
        }
    }
    (filled == 8).then_some(bytes)
}
