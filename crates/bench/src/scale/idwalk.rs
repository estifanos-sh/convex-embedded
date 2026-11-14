//! `idwalk <fixture>`: the device's id walk over the cases `packages/embedded/bench/idwalk.ts`
//! feeds the deployment's (`docs/spec/fields/lineage.yaml, Row`).
use std::process::ExitCode;

use sequence::Kind;
use storage::walk::Walk;
use storage::{Kinds, MergeFieldKind, Value};

fn merged(field: &Value) -> Option<(String, Kind)> {
    let kind = match field.get("kind")?.as_str()? {
        "count" => MergeFieldKind::Count,
        "set" => MergeFieldKind::Set,
        "object" => MergeFieldKind::Object,
        "list" => MergeFieldKind::List,
        "tree" => MergeFieldKind::Tree,
        "text" => MergeFieldKind::Text,
        _ => return None,
    };
    Some((
        field.get("field")?.as_str()?.to_owned(),
        Kinds::of(kind, field.get("shape")),
    ))
}

fn texts(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(text) = args
        .get(1)
        .and_then(|path| std::fs::read_to_string(path).ok())
    else {
        eprintln!("usage: bench scale idwalk <fixture.json>");
        return ExitCode::FAILURE;
    };
    let fixture = match storage::json::value(&text) {
        Ok(fixture) => fixture,
        Err(error) => {
            eprintln!("the id-walk fixture is no JSON: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut held = true;
    for case in fixture
        .get("cases")
        .and_then(Value::as_array)
        .unwrap_or_default()
    {
        let declared = Kind::Map(
            case.get("mergeFields")
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(merged)
                .collect(),
        );
        let mut found = Vec::new();
        if let (Some(walk), Some(value)) = (
            case.get("validator")
                .and_then(|validator| Walk::compile(validator, Some(&declared))),
            case.get("value"),
        ) {
            walk.references(value, "", &mut found);
        }
        found.sort_unstable();
        let mut wanted = texts(case.get("pointers"));
        wanted.sort_unstable();
        let name = case.get("name").and_then(Value::as_str).unwrap_or("");
        let verdict = if found == wanted { "held" } else { "broken" };
        println!("idwalk {verdict} {name}: {}", found.join(" "));
        held &= found == wanted;
    }
    if held {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
