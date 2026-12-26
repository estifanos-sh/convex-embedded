//! docs/spec/storage/outbox.md, Args

/// docs/spec/storage/outbox.md, Files
#[must_use]
pub fn names(path: &str) -> [String; 4] {
    crate::files::Files::OUTBOX.map(|suffix| format!("{path}-{suffix}"))
}

/// docs/spec/fields/sealed.yaml, Laid
pub const LAID: &str = "$laid";

/// docs/spec/fields/sealed.yaml, Laid
#[must_use]
pub fn marks(args: &value::Object) -> Vec<(String, value::Value)> {
    args.iter()
        .filter_map(|(name, field)| match field {
            value::Value::Object(mark) if mark.len() == 1 => {
                Some((name.to_owned(), mark.get(LAID)?.clone()))
            }
            _ => None,
        })
        .collect()
}

/// docs/spec/fields/sealed.yaml, Laid
#[must_use]
pub fn typed(laid: value::Value) -> Option<value::Value> {
    match laid {
        value::Value::Array(kept) => match <[value::Value; 1]>::try_from(kept) {
            Ok([plain]) => Some(plain),
            Err(kept) => match <[value::Value; 2]>::try_from(kept) {
                Ok([value::Value::Null, typed]) => Some(typed),
                _ => None,
            },
        },
        _ => None,
    }
}
