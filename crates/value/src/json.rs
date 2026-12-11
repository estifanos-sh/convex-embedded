use crate::Value;

impl Value {
    /// docs/spec/runtime/value.yaml, Json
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
