use storage::{WIRE_READ_ARGS, WIRE_READ_ARGUMENT, WIRE_READ_MODULE};

use crate::{ConvexArgs, RemoteError, RemoteResult, config::RemoteFunction, sync::Value};

/// docs/spec/sync/link.yaml, Decoded
pub(crate) struct Number;

impl Number {
    /// docs/spec/sync/link.yaml, Decoded
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the value is finite, integral, and inside i64's range on the line above"
    )]
    #[must_use]
    pub(crate) fn decode(value: f64) -> Option<i64> {
        const LIMIT: f64 = 9_223_372_036_854_775_808.0;
        (value.fract() == 0.0 && (-LIMIT..LIMIT).contains(&value)).then_some(value as i64)
    }

    /// docs/spec/sync/link.yaml, Written
    #[expect(
        clippy::cast_precision_loss,
        reason = "ordinals, byte sizes, and milliseconds all sit far below 2^53"
    )]
    #[must_use]
    pub(crate) fn encode(value: i64) -> f64 {
        value as f64
    }
}

/// docs/spec/sync/link.yaml, Written
pub(crate) trait Wire {
    fn wire(self) -> Value;
}

impl Wire for Value {
    fn wire(self) -> Value {
        self
    }
}

impl Wire for &str {
    fn wire(self) -> Value {
        Value::String(self.to_owned())
    }
}

/// docs/spec/sync/link.yaml, Written
impl<T: Wire> Wire for Option<T> {
    fn wire(self) -> Value {
        self.map_or(Value::Null, Wire::wire)
    }
}

impl Wire for &[u8] {
    fn wire(self) -> Value {
        Value::Bytes(self.to_vec())
    }
}

impl Wire for bool {
    fn wire(self) -> Value {
        Value::Boolean(self)
    }
}

impl Wire for f64 {
    fn wire(self) -> Value {
        Value::Float64(self)
    }
}

impl Wire for u64 {
    fn wire(self) -> Value {
        crate::push::count(self)
    }
}

impl Wire for i64 {
    fn wire(self) -> Value {
        Value::Int64(self)
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn wire(self) -> Value {
        Value::Array(self.into_iter().map(Wire::wire).collect())
    }
}

/// docs/spec/sync/link.yaml, Written
#[derive(Clone, Default)]
pub(crate) struct Object(::value::Object);

impl Object {
    #[must_use]
    pub(crate) fn value(mut self, name: &str, value: Value) -> Self {
        self.0.insert(name.to_owned(), value);
        self
    }

    #[must_use]
    pub(crate) fn field(self, name: &str, field: impl Wire) -> Self {
        self.value(name, field.wire())
    }

    /// docs/spec/sync/link.yaml, Written
    #[must_use]
    pub(crate) fn optional(self, name: &str, field: Option<impl Wire>) -> Self {
        match field {
            Some(field) => self.field(name, field),
            None => self,
        }
    }

    #[must_use]
    pub(crate) fn text(self, name: &str, text: &str) -> Self {
        self.value(name, Value::String(text.to_owned()))
    }

    /// docs/spec/sync/link.yaml, Written
    #[must_use]
    pub(crate) fn number(self, name: &str, number: i64) -> Self {
        self.value(name, Value::Float64(Number::encode(number)))
    }

    #[must_use]
    pub(crate) fn finish(self) -> Value {
        Value::Object(self.0)
    }

    /// docs/spec/sync/link.yaml, Written
    #[must_use]
    pub(crate) fn request(self) -> ConvexArgs {
        ::value::Object::from([("request".to_owned(), self.finish())])
    }

    /// docs/spec/sync/pages.yaml, Transport
    pub(crate) fn read(mut self, query: &str) -> RemoteResult<(RemoteFunction, ConvexArgs)> {
        let (Some(Value::String(name)), Some(args @ Value::Object(_))) =
            (self.0.remove(query), self.0.remove("args"))
        else {
            return Err(RemoteError::protocol(
                "a page's read names no query and arguments",
            ));
        };
        Ok((
            RemoteFunction::parse(&format!("{WIRE_READ_MODULE}/{name}"))?,
            ::value::Object::from([
                (WIRE_READ_ARGUMENT.to_owned(), self.finish()),
                (WIRE_READ_ARGS.to_owned(), args),
            ]),
        ))
    }
}
