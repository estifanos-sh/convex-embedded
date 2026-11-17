use crate::{Hosted, Minted, Object, Value};

/// A table's document validator (convex-js `ValidatorJSON`), compiled once, which checks a
/// written row and refuses it in the words TypeScript's `validateJson` (`client/validate.ts`)
/// uses. Where a row breaks it in several
/// places, the refusal names the first in Convex's value order: an object's undeclared field
/// before any other fault, then its fields by name in UTF-8 order, as convex-backend walks them.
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
    Function,
    Id(Box<str>),
    Literal(Literal),
    Array(Box<Node>),
    /// Its fields in ascending order of their names.
    Object(Box<[Field]>),
    Record(Box<(Node, Node)>),
    Union(Box<[Node]>),
    /// A validator this law does not name, which nothing is refused by.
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
    /// A literal no value equals.
    Never,
}

/// One step from the row to the value a refusal names: a field, an item, or a record key, which
/// a path prints as `.name`, `[index]` and `.name key`.
#[derive(Clone, Copy)]
enum Step<'a> {
    Field(&'a str),
    Item(usize),
    Key(&'a str),
}

impl Validator {
    /// The validator `document` declares; each field `absent` names, a dotted path into nested
    /// objects for one held inside a plain value, may be absent, as a row's collaborative fields
    /// are, which it holds apart.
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
            "function" => Node::Function,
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

    /// What `value` breaks of the validator, named under `root`, or `None` when it holds it.
    /// `numbers` answers a table's number, which every hosted id of it carries, or `None` while
    /// the caller has not learned it, when any hosted id is held for the deployment to judge.
    #[must_use]
    pub fn refusal(
        &self,
        value: &Value,
        root: &str,
        numbers: &dyn Fn(&str) -> Option<u32>,
    ) -> Option<String> {
        Check {
            root,
            steps: Vec::new(),
            silent: 0,
            numbers,
        }
        .value(value, &self.root)
    }
}

impl Node {
    /// Makes the field at the dotted `path` optional, through each object on the way.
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

impl Literal {
    fn of(literal: &Value) -> Self {
        match literal {
            Value::Float64(number) => Self::Number(*number),
            Value::String(text) => Self::String(text.as_str().into()),
            Value::Boolean(value) => Self::Boolean(*value),
            Value::Null => Self::Null,
            Value::Object(fields) if fields.len() == 1 => fields
                .get("$integer")
                .and_then(Value::as_str)
                .and_then(int64)
                .map_or(Self::Never, Self::Int64),
            _ => Self::Never,
        }
    }

    /// Whether `value` is this literal, as `Value.equal` compares them: `0` and `-0` apart, every
    /// NaN alike.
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

/// One check of a row: where it stands, for a refusal to name.
struct Check<'a> {
    root: &'a str,
    steps: Vec<Step<'a>>,
    /// How many unions enclose the check: a member's refusal is dropped for the next member or
    /// the union's own, so inside one a refusal is an empty string, built without an allocation.
    silent: usize,
    numbers: &'a dyn Fn(&str) -> Option<u32>,
}

impl<'a> Check<'a> {
    fn at(&self) -> String {
        let mut path = self.root.to_owned();
        self.path(&mut path);
        path
    }

    /// Appends the steps from the root to `path`, as Convex's `Path:` names them.
    fn path(&self, path: &mut String) {
        for step in &self.steps {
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
                Step::Key(name) => {
                    path.push('.');
                    path.push_str(name);
                    path.push_str(" key");
                }
            }
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(&self, what: &str, value: &Value) -> String {
        if self.silent > 0 {
            return String::new();
        }
        format!("{} {what}{}", self.at(), received(value))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn said(&self, words: impl FnOnce(&str) -> String) -> String {
        if self.silent > 0 {
            return String::new();
        }
        words(&self.at())
    }

    /// Checks `value` against `node`.
    fn value(&mut self, value: &'a Value, node: &'a Node) -> Option<String> {
        match (node, value) {
            (Node::Union(members), _) => {
                self.silent += 1;
                let held = members
                    .iter()
                    .any(|member| self.value(value, member).is_none());
                self.silent -= 1;
                if held {
                    return None;
                }
                Some(self.refused("does not match any union member", value))
            }
            (Node::Array(item), Value::Array(items)) => {
                for (index, entry) in items.iter().enumerate() {
                    self.steps.push(Step::Item(index));
                    let refused = self.value(entry, item);
                    self.steps.pop();
                    if refused.is_some() {
                        return refused;
                    }
                }
                None
            }
            (Node::Object(fields), Value::Object(object)) => self.object(object, fields),
            (Node::Record(pair), Value::Object(object)) => self.record(object, &pair.0, &pair.1),
            (Node::Any | Node::Unknown, _)
            | (Node::String, Value::String(_))
            | (Node::Number, Value::Float64(_))
            // A pending commit timestamp is checked as the `Int64(i64::MAX)` convex-backend
            // validates in its place (`to_document_with_max_commit_ts`).
            | (Node::Bigint | Node::CommitTs, Value::Int64(_) | Value::CommitTs)
            | (Node::Boolean, Value::Boolean(_))
            | (Node::Bytes, Value::Bytes(_))
            | (Node::Null, Value::Null) => None,
            (Node::Id(table), Value::String(text)) => (!self.id(text, table)).then(|| {
                match Minted::decode(text) {
                    Some(minted) => self.said(|_| {
                        let mut path = String::new();
                        self.path(&mut path);
                        crossed(&path, table, minted.table, text)
                    }),
                    None => self.said(|at| foreign(at, table, text)),
                }
            }),
            (Node::Function, Value::String(text)) if handle(text) => None,
            (Node::Function, _) => Some(self.refused("must be a function handle", value)),
            (Node::Id(_), _) => Some(self.refused("must be an id", value)),
            (Node::Literal(literal), _) => {
                (!literal.holds(value)).then(|| self.refused("must be the literal value", value))
            }
            (Node::String, _) => Some(self.refused("must be a string", value)),
            (Node::Number, _) => Some(self.refused("must be a number", value)),
            (Node::Bigint, _) => Some(self.refused("must be an int64", value)),
            (Node::CommitTs, _) => Some(self.refused("must be a commit timestamp", value)),
            (Node::Boolean, _) => Some(self.refused("must be a boolean", value)),
            (Node::Bytes, _) => Some(self.refused("must be bytes", value)),
            (Node::Null, _) => Some(self.refused("must be null", value)),
            (Node::Array(_), _) => Some(self.refused("must be an array", value)),
            (Node::Object(_) | Node::Record(_), _) => {
                Some(self.refused("must be an object", value))
            }
        }
    }

    fn object(&mut self, object: &'a Object, fields: &'a [Field]) -> Option<String> {
        let mut undeclared: Option<&'a str> = None;
        let mut first: Option<String> = None;
        let mut next = 0;
        for (key, entry) in object.iter() {
            while let Some(field) = fields.get(next).filter(|field| &*field.name < key) {
                self.absent(field, undeclared.is_none() && first.is_none(), &mut first);
                next += 1;
            }
            match fields.get(next).filter(|field| &*field.name == key) {
                Some(field) => {
                    if undeclared.is_none() && first.is_none() {
                        self.steps.push(Step::Field(&field.name));
                        first = self.value(entry, &field.node);
                        self.steps.pop();
                    }
                    next += 1;
                }
                None => {
                    undeclared.get_or_insert(key);
                }
            }
        }
        for field in &fields[next.min(fields.len())..] {
            self.absent(field, undeclared.is_none() && first.is_none(), &mut first);
        }
        match undeclared {
            Some(key) => Some(self.said(|at| format!("{at}.{key} is not a declared field"))),
            None => first,
        }
    }

    /// A declared field the row leaves out: refused unless it is optional, while `open`.
    fn absent(&mut self, field: &'a Field, open: bool, first: &mut Option<String>) {
        if open && !field.optional {
            self.steps.push(Step::Field(&field.name));
            *first = Some(self.said(|at| format!("{at} is required but absent")));
            self.steps.pop();
        }
    }

    fn record(&mut self, object: &'a Object, keys: &'a Node, values: &'a Node) -> Option<String> {
        for (key, entry) in object.iter() {
            let mut first = self.record_key(key);
            if first.is_none() {
                self.steps.push(Step::Key(key));
                first = self
                    .text(key, keys)
                    .map(|what| self.said(|at| format!("{at} {what}")));
                if let (None, Node::Id(table)) = (&first, keys)
                    && !self.id(key, table)
                {
                    first = Some(self.said(|at| foreign(at, table, key)));
                }
                self.steps.pop();
            }
            if first.is_none() {
                self.steps.push(Step::Field(key));
                first = self.value(entry, values);
                self.steps.pop();
            }
            if first.is_some() {
                return first;
            }
        }
        None
    }

    /// What a record key `text` breaks of `node`, checked as the string it is, but an id, which
    /// [`Self::record`] names in its own words.
    fn text(&self, text: &str, node: &Node) -> Option<&'static str> {
        Some(match node {
            Node::String | Node::Any | Node::Unknown | Node::Id(_) => return None,
            Node::Literal(literal) => {
                if literal.holds(&Value::String(text.to_owned())) {
                    return None;
                }
                "must be the literal value; received a string"
            }
            Node::Union(members) => {
                if members.iter().any(|member| self.member(text, member)) {
                    return None;
                }
                "does not match any union member; received a string"
            }
            Node::Number => "must be a number; received a string",
            Node::Bigint => "must be an int64; received a string",
            Node::CommitTs => "must be a commit timestamp; received a string",
            Node::Boolean => "must be a boolean; received a string",
            Node::Bytes => "must be bytes; received a string",
            Node::Null => "must be null; received a string",
            Node::Function => {
                if handle(text) {
                    return None;
                }
                "must be a function handle; received a string"
            }
            Node::Array(_) => "must be an array; received a string",
            Node::Object(_) | Node::Record(_) => "must be an object; received a string",
        })
    }

    /// Whether the string `text` holds `node`, a union's member.
    fn member(&self, text: &str, node: &Node) -> bool {
        match node {
            Node::Id(table) => self.id(text, table),
            _ => self.text(text, node).is_none(),
        }
    }

    /// Whether the UTF-8 `text` is an id of `table`: one minted for it, or a deployment's of its
    /// table number, any one while that is unknown.
    fn id(&self, text: &str, table: &str) -> bool {
        Minted::decode(text).is_some_and(|id| id.table == table)
            || Hosted::decode(text)
                .is_some_and(|id| (self.numbers)(table).is_none_or(|number| number == id.table))
    }

    fn record_key(&self, key: &str) -> Option<String> {
        let what = match key.as_bytes().first() {
            None => return Some(self.said(|at| format!("{at}: record keys must be nonempty"))),
            Some(b'$') => "starts with a reserved '$'",
            Some(b'_') => "starts with a reserved '_'",
            // A byte outside printable ASCII is a control character or part of a character past
            // ASCII, which a UTF-16 unit of 127 or more spells.
            _ if key.bytes().any(|byte| !(b' '..0x7f).contains(&byte)) => {
                "must contain only non-control ASCII characters"
            }
            _ => return None,
        };
        Some(self.said(|at| format!("{at}: record key \"{key}\" {what}")))
    }
}

/// Whether `text` is a function handle as convex-backend parses one (`FunctionHandle::from_str`):
/// docs/spec/errors/codes.yaml, Handle.
fn handle(text: &str) -> bool {
    text.strip_prefix("function://")
        .and_then(|suffix| suffix.split('#').next())
        .and_then(Hosted::decode)
        .is_some()
}

/// What a refusal says it received, as `received` in `client/validate.ts` words it.
fn received(value: &Value) -> &'static str {
    match value {
        Value::Null => "; received null",
        Value::Array(_) => "; received an array",
        Value::Bytes(_) => "; received bytes",
        Value::Object(_) | Value::CommitTs => "; received an object",
        Value::String(_) => "; received a string",
        Value::Float64(_) => "; received a number",
        Value::Int64(_) => "; received a bigint",
        Value::Boolean(_) => "; received a boolean",
    }
}

/// The refusal of an id minted for `found` where an id of `table` belongs, as Convex words it
/// (convex-backend `ValidationError::TableNamesDoNotMatch`).
#[cold]
#[optimize(size)]
#[inline(never)]
fn crossed(path: &str, table: &str, found: &str, text: &str) -> String {
    let context = if path.is_empty() {
        String::new()
    } else {
        format!("Path: {path}")
    };
    format!(
        "Found ID {} from table `{found}`, which does not match the table name in validator `v.id({})`.{context}",
        json(text),
        json(table)
    )
}

/// The refusal of `text` where an id of `table` belongs.
#[cold]
#[optimize(size)]
#[inline(never)]
fn foreign(at: &str, table: &str, text: &str) -> String {
    format!(
        "{at} must be an id for table {table}; received {}. If this id came from stale local data, clear this application's local embedded data.",
        json(text)
    )
}

/// The int64 convex-js `jsonToConvex` reads from `{"$integer": base64}`: eight little-endian bytes.
fn int64(base64: &str) -> Option<i64> {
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
    (filled == 8).then(|| i64::from_le_bytes(bytes))
}

/// `text` as `JSON.stringify` writes a string.
fn json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str("\\u");
                let code = ch as u32;
                for shift in [12, 8, 4, 0] {
                    out.push(char::from_digit((code >> shift) & 0xf, 16).unwrap_or('0'));
                }
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}
