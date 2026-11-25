use std::borrow::Cow;

use rustc_hash::FxHashMap;
use sequence::{Id, Kind, Values, Writer};
use value::{Object, Reader, Refusal, Value, Writer as Bytes};

/// docs/spec/fields/log.yaml, Unlanded
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Names {
    pairs: Vec<(String, String)>,
}

/// Each list's and tree's items in `value`, an array before the kinds nested in its items, with
/// whether they are a tree's nodes.
fn arrays(kind: &Kind, value: &mut Value, visit: &mut dyn FnMut(&mut [Value], bool)) {
    match (kind, value) {
        (Kind::Map(keys), Value::Object(fields)) => {
            for (key, nested) in keys {
                if let Some(value) = fields.get_mut(key) {
                    arrays(nested, value, visit);
                }
            }
        }
        (Kind::List(item) | Kind::Tree(item), Value::Array(values)) if !kind.plain() => {
            visit(values, matches!(kind, Kind::Tree(_)));
            for value in values {
                arrays(item, value, visit);
            }
        }
        _ => {}
    }
}

fn items(kind: &Kind, value: &mut Value, visit: &mut dyn FnMut(&mut Object, bool)) {
    arrays(kind, value, &mut |values, tree| {
        for value in values {
            if let Value::Object(fields) = value {
                visit(fields, tree);
            }
        }
    });
}

/// A tree node's `_id` and `parent` as `named` maps them, each other left as written.
fn renamed(fields: &mut Object, tree: bool, named: &FxHashMap<&str, &str>) {
    for key in ["_id", "parent"] {
        if key == "parent" && !tree {
            continue;
        }
        if let Some(Value::String(id)) = fields.get(key)
            && let Some(to) = named.get(id.as_str())
        {
            let to = Value::String((*to).to_owned());
            fields.insert(key, to);
        }
    }
}

fn id_of(fields: &Object) -> Option<String> {
    match fields.get("_id") {
        Some(Value::String(id)) => Some(id.clone()),
        _ => None,
    }
}

impl Names {
    pub(crate) fn stripped(kind: &Kind, value: &Value) -> Value {
        let mut stripped = value.clone();
        arrays(kind, &mut stripped, &mut |values, tree| {
            let at: FxHashMap<String, f64> = if tree {
                values
                    .iter()
                    .enumerate()
                    .filter_map(|(at, value)| match Values::get(value, "_id") {
                        Some(Value::String(id)) => {
                            Some((id.clone(), u32::try_from(at).ok().map(f64::from)?))
                        }
                        _ => None,
                    })
                    .collect()
            } else {
                FxHashMap::default()
            };
            for value in values {
                if let Value::Object(fields) = value {
                    fields.remove("_id");
                    if let Some(Value::String(parent)) = fields.get("parent")
                        && let Some(index) = at.get(parent)
                    {
                        let index = Value::Float64(*index);
                        fields.insert("parent", index);
                    }
                }
            }
        });
        stripped
    }

    /// docs/spec/fields/kinds.yaml, Opaque: whether `value` holds an item a fold mints an id.
    pub(crate) fn unnamed(kind: &Kind, value: &Value) -> bool {
        match (kind, value) {
            (Kind::Map(keys), Value::Object(fields)) => keys.iter().any(|(key, nested)| {
                fields
                    .get(key)
                    .is_some_and(|value| Self::unnamed(nested, value))
            }),
            (Kind::List(item) | Kind::Tree(item), Value::Array(values)) if !kind.plain() => values
                .iter()
                .any(|value| Values::get(value, "_id").is_none() || Self::unnamed(item, value)),
            _ => false,
        }
    }

    pub(crate) fn new(kind: &Kind, base: &Value, seeded: &Value) -> Self {
        let (mut real, mut local) = (Vec::new(), Vec::new());
        items(kind, &mut base.clone(), &mut |fields, _| {
            real.push(id_of(fields));
        });
        items(kind, &mut seeded.clone(), &mut |fields, _| {
            local.push(id_of(fields));
        });
        Self {
            pairs: real
                .into_iter()
                .zip(local)
                .filter_map(|(real, local)| Some((real?, local?)))
                .collect(),
        }
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// `None` when `written` names an item neither the base held nor `writer` minted.
    pub(crate) fn local<'v>(
        &self,
        kind: &Kind,
        writer: Writer,
        written: &'v Value,
    ) -> Option<Cow<'v, Value>> {
        if !matches!(kind, Kind::List(_) | Kind::Tree(_) | Kind::Map(_)) {
            return Some(Cow::Borrowed(written));
        }
        let named: FxHashMap<&str, &str> = self
            .pairs
            .iter()
            .map(|(real, local)| (real.as_str(), local.as_str()))
            .collect();
        let mut value = written.clone();
        let mut reached = true;
        items(kind, &mut value, &mut |fields, tree| {
            if let Some(id) = id_of(fields)
                && !named.contains_key(id.as_str())
                && Id::parse(&id).is_none_or(|id| id.writer != writer)
            {
                reached = false;
            }
            renamed(fields, tree, &named);
        });
        reached.then_some(Cow::Owned(value))
    }

    pub(crate) fn real(&self, kind: &Kind, rendered: &mut Value) {
        if self.is_empty() {
            return;
        }
        let named: FxHashMap<&str, &str> = self
            .pairs
            .iter()
            .map(|(real, local)| (local.as_str(), real.as_str()))
            .collect();
        items(kind, rendered, &mut |fields, tree| {
            renamed(fields, tree, &named);
        });
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.count(self.pairs.len());
        for (real, local) in &self.pairs {
            out.str(real);
            out.str(local);
        }
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let count = reader.count()?;
        let mut pairs = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let real = reader.str()?;
            let local = reader.str()?;
            pairs.push((real, local));
        }
        reader.finish()?;
        Ok(Self { pairs })
    }
}
