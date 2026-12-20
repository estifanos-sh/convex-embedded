//! docs/spec/search/vector.yaml, Surface

use storage::{Step, TableDef, VectorHit, VectorSpec};
use value::{Limits, Object, Value};

use super::registry::Registry;
use super::session::{Fault, authored, fault, invalid, unsupported};

/// docs/spec/search/vector.yaml, Filter
type Pairs = Vec<(String, Option<Vec<u8>>)>;

fn text<'v>(value: &'v Value, name: &str) -> Result<&'v str, Fault> {
    match value.get(name) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(fault(
            "EMBEDDED_INVALID_ARGUMENT",
            &format!("vectorSearch's {name} is not a string"),
        )),
    }
}

/// docs/spec/search/vector.yaml, Filter
fn pairs(expression: &Value, out: &mut Pairs) -> Result<(), Fault> {
    let object = expression.as_object();
    if let Some(items) = object
        .and_then(|object| object.get("$or"))
        .and_then(Value::as_array)
    {
        for item in items {
            pairs(item, out)?;
        }
        return Ok(());
    }
    let Some(eq) = object.and_then(|object| object.get("$eq")) else {
        return Err(invalid(
            "Filters should be a combination of `q.eq` and `q.or`.",
        ));
    };
    let operands = eq.as_array().unwrap_or(&[]);
    let field = operands
        .first()
        .and_then(|field| match field.get("$field") {
            Some(Value::String(field)) => Some(field.clone()),
            _ => None,
        });
    let literal = operands
        .get(1)
        .and_then(|literal| literal.get("$literal"))
        .and_then(Value::as_array);
    match (field, literal, operands.len()) {
        (Some(field), Some(literal), 2) if literal.len() <= 1 => {
            out.push((field, literal.first().map(Value::encode)));
            Ok(())
        }
        _ => Err(invalid(
            "`q.eq` must take a field path as its first argument and a value as its second",
        )),
    }
}

/// docs/spec/search/vector.yaml, Surface
fn limit(argument: &Value) -> Result<usize, Fault> {
    let limit = match argument.get("limit") {
        None | Some(Value::Null) => return Ok(Limits::VECTOR_RESULTS_DEFAULT),
        Some(Value::Float64(limit)) => *limit,
        Some(_) => -1.0,
    };
    if !(limit.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&limit)) {
        return Err(fault(
            "EMBEDDED_INVALID_ARGUMENT",
            "vectorSearch's limit is not a u32",
        ));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "docs/spec/search/vector.yaml, Surface"
    )]
    let limit = limit as usize;
    if limit > Limits::VECTOR_RESULTS {
        return Err(invalid(&format!(
            "Vector queries can fetch at most {} results, requested {limit}.",
            Limits::VECTOR_RESULTS
        )));
    }
    Ok(limit)
}

/// docs/spec/search/vector.yaml, Surface, Indexed
fn vector(argument: &Value) -> Result<Vec<f32>, Fault> {
    let items = argument
        .get("vector")
        .and_then(Value::as_array)
        .unwrap_or(&[]);
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "docs/spec/search/vector.yaml, Indexed"
            )]
            Value::Float64(element) if element.is_finite() => out.push(*element as f32),
            _ => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "vectorSearch's vector holds an element that is not a finite number",
                ));
            }
        }
    }
    Ok(out)
}

/// docs/spec/search/vector.yaml, Surface
pub(crate) fn search(
    store: &Step<'_>,
    registry: &Registry,
    argument: &Value,
) -> Result<Value, Fault> {
    let (table, index) = (text(argument, "table")?, text(argument, "index")?);
    let vector = vector(argument)?;
    let limit = limit(argument)?;
    let mut filter = Pairs::new();
    if let Some(expression) = argument.get("filter").filter(|held| **held != Value::Null) {
        pairs(expression, &mut filter)?;
    }
    let def = match store.table(table) {
        Ok(def) => def,
        Err(_) if registry.hosts(table) => {
            return Err(unsupported(&format!(
                "Local functions cannot access non-replicated table {table}."
            )));
        }
        Err(_) => return Ok(Value::Array(Vec::new())),
    };
    let name = format!("{table}.{index}");
    let declared = held(&def, index, &name)?;
    for (field, _) in &filter {
        if !declared.filters.contains(field) {
            return Err(invalid(&format!(
                "Vector query against {name} contains a filter on {field:?} but that field \
                     isn't indexed for filtering in `filterFields`."
            )));
        }
    }
    filter.sort();
    filter.dedup();
    if filter.len() > Limits::VECTOR_FILTER_PAIRS {
        return Err(invalid(&format!(
            "Vector query against {name} has too many conditions. Max: {} Actual: {}",
            Limits::VECTOR_FILTER_PAIRS,
            filter.len()
        )));
    }
    if vector.len() != declared.dimensions {
        return Err(invalid(&format!(
            "Expected a vector with dimensions {}, received {}.",
            declared.dimensions,
            vector.len()
        )));
    }
    let hits = store
        .doc()
        .vector()
        .search(&VectorSpec {
            table: table.to_owned(),
            index: index.to_owned(),
            vector,
            limit,
            filter,
        })
        .map_err(authored)?;
    Ok(Value::Array(
        hits.into_iter()
            .map(|VectorHit { id, score }| {
                let mut row = Object::default();
                row.insert("_id", Value::String(id));
                row.insert("_score", Value::Float64(f64::from(score)));
                Value::Object(row)
            })
            .collect(),
    ))
}

/// docs/spec/search/vector.yaml, Surface
fn held<'d>(
    def: &'d TableDef,
    index: &str,
    name: &str,
) -> Result<&'d storage::VectorIndexDef, Fault> {
    if def.staged_vectors.iter().any(|staged| staged == index) {
        return Err(invalid(&format!(
            "Index {name} is currently staged and not available to query until it is enabled."
        )));
    }
    if let Some(declared) = def.vector_indexes.iter().find(|held| held.name == index) {
        return Ok(declared);
    }
    let other = def
        .indexes
        .iter()
        .chain(&def.search_indexes)
        .any(|held| held.name == index);
    Err(if other {
        invalid(&format!("Index {name} is not a vector index"))
    } else {
        invalid(&format!("Index {name} not found."))
    })
}
