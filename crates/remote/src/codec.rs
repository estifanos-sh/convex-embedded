use crate::{ConvexArgs, sync::Value};

/// A wire number: JSON and JavaScript carry every number as a double.
pub(crate) struct Number;

impl Number {
    /// The integer an `f64` holds exactly, or `None`: a fraction or a magnitude past `i64` is
    /// not an integer at all.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the value is finite, integral, and inside i64's range on the line above"
    )]
    #[must_use]
    pub(crate) fn decode(value: f64) -> Option<i64> {
        const LIMIT: f64 = 9_223_372_036_854_775_808.0;
        (value.fract() == 0.0 && (-LIMIT..LIMIT).contains(&value)).then_some(value as i64)
    }

    /// A count as the double the wire carries; every count here is far below 2^53.
    #[expect(
        clippy::cast_precision_loss,
        reason = "ordinals, byte sizes, and milliseconds all sit far below 2^53"
    )]
    #[must_use]
    pub(crate) fn encode(value: i64) -> f64 {
        value as f64
    }
}

/// A Convex object built a field at a time, as a request's arguments carry it.
#[derive(Clone, Default)]
pub(crate) struct Object(::value::Object);

impl Object {
    /// The object holding `fields`, to which more are added.
    #[must_use]
    pub(crate) const fn of(fields: ::value::Object) -> Self {
        Self(fields)
    }

    #[must_use]
    pub(crate) fn value(mut self, name: &str, value: Value) -> Self {
        self.0.insert(name.to_owned(), value);
        self
    }

    #[must_use]
    pub(crate) fn text(self, name: &str, text: &str) -> Self {
        self.value(name, Value::String(text.to_owned()))
    }

    /// A count or millisecond time, as the double JavaScript reads it.
    #[must_use]
    pub(crate) fn number(self, name: &str, number: i64) -> Self {
        self.value(name, Value::Float64(Number::encode(number)))
    }

    #[must_use]
    pub(crate) fn finish(self) -> Value {
        Value::Object(self.0)
    }

    #[must_use]
    pub(crate) fn fields(self) -> ::value::Object {
        self.0
    }

    /// The arguments `{ request }` that send this object.
    #[must_use]
    pub(crate) fn request(self) -> ConvexArgs {
        ::value::Object::from([("request".to_owned(), self.finish())])
    }
}
