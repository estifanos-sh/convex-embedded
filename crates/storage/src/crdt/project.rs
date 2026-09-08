//! The application value one materialized observation table reads as.
//!
//! The engine observes a flat table: one entry per active container, and a container published
//! inside another crosses as a reference scalar sitting beside its own observation rather than
//! inside it. That table is the merge answer; it is not a document. This is where the two are
//! joined, by resolving each reference against the table and inlining what it names.
//!
//! It mirrors `packages/embedded/src/kernel/project.ts` exactly, because the runtime lane reads a
//! field through this module while the hosted component reads the same groups through that one. A
//! divergence here is a field that renders one way on the device and another way in the component.

use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::error::StorageError;

/// The owner-path bound of `law:crdt-container-ref`, read from the other end.
///
/// Authoring rejects a sixty-fifth owner level, so no table a conforming peer produces nests deeper
/// than this. A table that does is not one this reader can render, and stopping is what keeps a
/// malformed one from being answered with an unbounded walk.
const OWNER_PATH_LIMIT: usize = 64;

/// One container's observation, resolved into the value an application reads.
pub(crate) fn project_container(table: &JsonValue, id: &str) -> Result<JsonValue, StorageError> {
    container(table, id, &mut Vec::new())
}

fn container(
    table: &JsonValue,
    id: &str,
    path: &mut Vec<String>,
) -> Result<JsonValue, StorageError> {
    // Ownership is a forest — a fresh reference may be published exactly once — so a cycle is a
    // table that broke that rule, and it is refused rather than walked until the bound catches it.
    if path.iter().any(|seen| seen == id) {
        return Err(StorageError::Unsatisfiable(format!(
            "CRDT container ownership is cyclic at {id}"
        )));
    }
    if path.len() > OWNER_PATH_LIMIT {
        return Err(StorageError::Unsatisfiable(format!(
            "CRDT container nesting exceeds {OWNER_PATH_LIMIT} owner levels"
        )));
    }
    let observed = table.get(id).ok_or_else(|| unknown_reference(id))?;
    path.push(id.to_owned());
    let value = observe(table, observed, path);
    path.pop();
    value
}

fn observe(
    table: &JsonValue,
    observed: &JsonValue,
    path: &mut Vec<String>,
) -> Result<JsonValue, StorageError> {
    match observed.get("kind").and_then(JsonValue::as_str) {
        Some("text") => Ok(JsonValue::String(
            observed
                .get("text")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_owned(),
        )),
        Some("count") => {
            let exact = observed
                .get("value")
                .and_then(JsonValue::as_str)
                .unwrap_or("0");
            // An exact sum crosses into the application as a number, which is the shape the field
            // has always had; a total past the safe range is a limit the count itself must carry.
            Ok(json!(exact.parse::<f64>().unwrap_or(0.0)))
        }
        Some("register") => match observed.get("value") {
            Some(value) if observed.get("assigned") == Some(&JsonValue::Bool(true)) => {
                scalar(table, value, path)
            }
            _ => Ok(JsonValue::Null),
        },
        Some("set") => {
            let mut values = Vec::new();
            for value in observed
                .get("values")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                values.push(scalar(table, value, path)?);
            }
            Ok(JsonValue::Array(values))
        }
        Some("map") => {
            let mut object = JsonMap::new();
            for entry in observed
                .get("entries")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let Some(key) = entry.get("key").and_then(JsonValue::as_str) else {
                    continue;
                };
                let value = match entry.get("value") {
                    Some(value) => scalar(table, value, path)?,
                    None => JsonValue::Null,
                };
                object.insert(key.to_owned(), value);
            }
            Ok(JsonValue::Object(object))
        }
        // The engine refuses these outright, so rendering one here would offer a document shape no
        // peer can actually merge.
        Some(kind @ ("sequence" | "tree")) => Err(StorageError::Unsatisfiable(format!(
            "CRDT engine does not implement {kind} containers"
        ))),
        _ => Err(StorageError::Unsatisfiable(
            "CRDT container observation names no kind".to_owned(),
        )),
    }
}

/// One canonical value as plain JSON, with a container reference replaced by what it names.
///
/// Dispatch is on the referenced observation's own kind, never on the reference's `kind` field:
/// both frame decoders write `text` there for every reference, including one to a map, because the
/// kind belongs to the container rather than to each use of it.
fn scalar(
    table: &JsonValue,
    value: &JsonValue,
    path: &mut Vec<String>,
) -> Result<JsonValue, StorageError> {
    match value.get("type").and_then(JsonValue::as_str) {
        Some("container") => {
            let id = value
                .get("containerId")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| unknown_reference("<unnamed>"))?;
            container(table, id, path)
        }
        Some("array") => {
            let mut items = Vec::new();
            for item in value
                .get("items")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                items.push(scalar(table, item, path)?);
            }
            Ok(JsonValue::Array(items))
        }
        Some("object") => {
            let mut object = JsonMap::new();
            for entry in value
                .get("entries")
                .and_then(JsonValue::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                if let Some(key) = entry.get("key").and_then(JsonValue::as_str) {
                    let inner = match entry.get("value") {
                        Some(inner) => scalar(table, inner, path)?,
                        None => JsonValue::Null,
                    };
                    object.insert(key.to_owned(), inner);
                }
            }
            Ok(JsonValue::Object(object))
        }
        _ => Ok(plain(value)),
    }
}

/// A leaf canonical value: everything that names no other container.
fn plain(value: &JsonValue) -> JsonValue {
    match value.get("type").and_then(JsonValue::as_str) {
        Some("null") => JsonValue::Null,
        Some("boolean" | "string") => value.get("value").cloned().unwrap_or(JsonValue::Null),
        Some("integer") => value
            .get("value")
            .and_then(JsonValue::as_str)
            .and_then(|text| text.parse::<f64>().ok())
            .map_or(JsonValue::Null, |number| json!(number)),
        Some("float") => value
            .get("bits")
            .and_then(JsonValue::as_str)
            .and_then(|bits| u64::from_str_radix(bits, 16).ok())
            .map_or(JsonValue::Null, |raw| json!(f64::from_bits(raw))),
        // Bytes have no plain rendering; they cross as themselves, which is what the client's own
        // reader does with them.
        _ => value.clone(),
    }
}

fn unknown_reference(id: &str) -> StorageError {
    StorageError::Unsatisfiable(format!(
        "CRDT container reference names no active container: {id}"
    ))
}

#[cfg(test)]
mod tests {
    use super::project_container;
    use crate::crdt::CrdtField;
    use crate::types::CrdtFieldKind;
    use serde_json::json;

    /// One canonical `CGRP/v1` frame carrying a nested document, spelled as bytes.
    ///
    /// The same frame is encoded operation by operation in
    /// `packages/embedded/tests/unit/native.ts`, which asserts these exact bytes before reading
    /// them through the TypeScript reader. Both sides then assert the projection below, so a
    /// divergence between the two readers fails one of them rather than passing quietly.
    const NESTED_DOC_FRAME: &str = concat!(
        "434752500100000118aabbccddeeff00112233445566778899000000000000000000000000000000",
        "00e91c4993b775b7164d5dce7f1fbf167e81dc807d747fb3bbcb36b9e0fc034c7500080003000500",
        "010500046d65746109010372656607aabbccddeeff00112233445566778899000000000000000000",
        "050004626f647907aabbccddeeff001122334455667788990000000000000000010501aabbccddee",
        "ff0011223344556677889900000000000000000005776f726473080207aabbccddeeff0011223344",
        "55667788990000000000000000020301780a01aabbccddeeff001122334455667788990000000000",
        "00000001000568656c6c6f0201aabbccddeeff001122334455667788990000000000000000020107",
    );

    fn bytes_of(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).expect("hex"))
            .collect()
    }

    #[test]
    fn a_nested_document_reads_the_same_through_the_field_as_through_the_component() {
        let mut field = CrdtField::default();
        field
            .admit(&bytes_of(NESTED_DOC_FRAME))
            .expect("the frame is canonical");
        assert_eq!(
            field.value(CrdtFieldKind::Doc).expect("projects"),
            json!({ "body": "hello", "meta": { "ref": { "words": [7.0, "x"] } } })
        );
    }

    fn reference(id: &str) -> serde_json::Value {
        // The placeholder both frame decoders write for every reference, whatever the kind of the
        // container it names.
        json!({ "type": "container", "containerId": id, "kind": "text" })
    }

    #[test]
    fn a_reference_projects_the_container_it_names_rather_than_its_placeholder_kind() {
        let table = json!({
            "": { "kind": "map", "entries": [
                { "key": "body", "value": reference("a:1:0") },
                { "key": "meta", "value": reference("a:1:1") },
            ] },
            "a:1:0": { "kind": "text", "text": "hello", "scalars": [], "marks": [] },
            "a:1:1": { "kind": "map", "entries": [
                { "key": "tags", "value": { "type": "array", "items": [
                    { "type": "string", "value": "x" },
                    reference("a:1:2"),
                ] } },
            ] },
            "a:1:2": { "kind": "count", "value": "7" },
        });
        assert_eq!(
            project_container(&table, "").expect("projects"),
            json!({ "body": "hello", "meta": { "tags": ["x", 7.0] } })
        );
    }

    #[test]
    fn a_reference_to_an_absent_container_is_a_defined_failure() {
        let table = json!({
            "": { "kind": "map", "entries": [{ "key": "body", "value": reference("gone") }] },
        });
        let error = project_container(&table, "").expect_err("refuses");
        assert!(
            format!("{error:?}").contains("names no active container"),
            "{error:?}"
        );
    }

    #[test]
    fn a_cycle_is_refused_rather_than_walked() {
        let table = json!({
            "": { "kind": "map", "entries": [{ "key": "a", "value": reference("a:1:0") }] },
            "a:1:0": { "kind": "map", "entries": [{ "key": "back", "value": reference("") }] },
        });
        let error = project_container(&table, "").expect_err("refuses");
        assert!(format!("{error:?}").contains("cyclic"), "{error:?}");
    }

    #[test]
    fn nesting_past_the_owner_path_bound_is_refused() {
        let mut table = serde_json::Map::new();
        let id = |level: usize| format!("a:1:{level}");
        table.insert(
            String::new(),
            json!({ "kind": "map", "entries": [{ "key": "next", "value": reference(&id(0)) }] }),
        );
        for level in 0..70 {
            table.insert(
                id(level),
                json!({ "kind": "map", "entries": [
                    { "key": "next", "value": reference(&id(level + 1)) },
                ] }),
            );
        }
        table.insert(id(70), json!({ "kind": "count", "value": "1" }));
        let table = serde_json::Value::Object(table);
        let error = project_container(&table, "").expect_err("refuses");
        assert!(format!("{error:?}").contains("owner levels"), "{error:?}");
    }

    #[test]
    fn an_unsupported_kind_is_refused_rather_than_rendered() {
        let table = json!({
            "": { "kind": "map", "entries": [{ "key": "items", "value": reference("a:1:0") }] },
            "a:1:0": { "kind": "sequence", "elements": [] },
        });
        let error = project_container(&table, "").expect_err("refuses");
        assert!(
            format!("{error:?}").contains("does not implement sequence"),
            "{error:?}"
        );
    }
}
