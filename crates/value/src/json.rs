use crate::Value;

impl Value {
    /// The value the JSON `text` spells, every number a float, read by `serde_json` at its default
    /// nesting bound and no other: as Convex reads the JSON a deployment carries a validator or a
    /// schema as, which nests deeper than [`crate::Limits::VALUE_NESTING`] admits a value.
    ///
    /// # Errors
    /// The words `serde_json` gives for text that is not JSON or nests past its bound.
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text)
            .map(plain)
            .map_err(|error| error.to_string())
    }
}

fn plain(json: serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(value) => Value::Boolean(value),
        serde_json::Value::Number(number) => Value::Float64(number.as_f64().unwrap_or(f64::NAN)),
        serde_json::Value::String(text) => Value::String(text),
        serde_json::Value::Array(items) => Value::Array(items.into_iter().map(plain).collect()),
        serde_json::Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(name, field)| (name, plain(field)))
                .collect(),
        ),
    }
}
