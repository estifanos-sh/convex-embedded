use crate::support;
use hegel::generators as gs;
use storage::{MergeAuthorPlan, StorageError};

#[test]
fn stateless_plan_requires_a_strict_commands_and_result_envelope() {
    assert!(MergeAuthorPlan::from_json(r#"{"commands":[]}"#).is_err());
    assert!(
        MergeAuthorPlan::from_json(r#"{"commands":[],"result":{"type":"null"},"extra":true}"#)
            .is_err()
    );
    assert!(MergeAuthorPlan::from_json(r#"{"commands":[],"result":{"type":"null"}}"#).is_ok());
}

#[test]
fn a_text_insert_plan_initializes_the_field_manifest() {
    use storage::{
        EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldAuthorRequest,
        MergeFieldDef, MergeFieldKind, StoreSchema, TableDef, TablePlacement,
    };
    let path = storage::testkit::Scratch::path("merge_author_plan_empty.db");
    let store = EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap();
    let mut schema: StoreSchema = support::schema();
    schema.tables.push(TableDef {
        search_indexes: Vec::new(),
        name: "notes".into(),
        placement: TablePlacement::Replicated,
        local_fields: vec![],
        columns: vec![],
        merge_fields: vec![MergeFieldDef {
            field: "body".into(),
            kind: MergeFieldKind::Text,
            optional: false,
            paged: false,
            projection: None,
            member: None,
        }],
        document: None,
        indexes: vec![],
    });
    store.setup(&schema).unwrap();
    store
        .id()
        .write(&IdMapping {
            table: "notes".into(),
            local_id: "n1".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    let execution = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "notes".into(),
                row_id: "n1".into(),
                field: "body".into(),
                kind: MergeFieldKind::Text,
            },
            MergeAuthorPlan::from_json(
                r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"hello"}],"result":{"type":"null"}}"#,
            )
            .unwrap(),
        )
        .unwrap();
    assert_ne!(execution.update, b"");
    let manifest = store
        .merge()
        .manifest()
        .read(&FieldAt::new("notes", "n1", "body"))
        .unwrap()
        .expect("manifest");
    assert_eq!(manifest.kind, MergeFieldKind::Text);
}

/// A plan nesting a command `depth` containers deep, under the plan byte bound even at the
/// deepest drawn, is refused as an invalid argument, never a stack overflow.
#[test]
fn a_plan_nested_past_the_parser_s_depth_is_refused() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let depth = tc.draw(gs::integers::<usize>().min_value(1).max_value(40_000));
        let objects: Vec<bool> = (0..depth).map(|_| tc.draw(gs::booleans())).collect();
        let mut plan = String::from(r#"{"result":{"type":"null"},"commands":["#);
        for object in &objects {
            plan.push_str(if *object { r#"{"k":"# } else { "[" });
        }
        plan.push_str("null");
        for object in objects.iter().rev() {
            plan.push(if *object { '}' } else { ']' });
        }
        plan.push_str("]}");
        assert!(matches!(
            MergeAuthorPlan::from_json(&plan),
            Err(StorageError::InvalidArgument(_))
        ));
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A plan is decoded while it holds at most 256 commands in at most 256 KiB of JSON, and refused
/// as an invalid argument one command or one byte past either bound.
#[test]
fn a_plan_decodes_up_to_its_command_and_byte_bounds_and_refuses_past_them() {
    const BYTES: usize = 262_144;
    const COMMANDS: usize = 256;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let commands = tc.draw(gs::integers::<usize>().min_value(250).max_value(262));
        let command = r#"{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"a"}"#;
        let mut plan = String::from(r#"{"result":{"type":"null"},"commands":["#);
        plan.push_str(&vec![command; commands].join(","));
        plan.push(']');
        let length = BYTES - 2 + tc.draw(gs::integers::<usize>().max_value(4));
        plan.push_str(&" ".repeat(length - plan.len() - 1));
        plan.push('}');
        assert_eq!(plan.len(), length);
        let decoded = MergeAuthorPlan::from_json(&plan);
        if commands <= COMMANDS && length <= BYTES {
            decoded.expect("a plan within its bounds");
        } else {
            assert!(
                matches!(decoded, Err(StorageError::InvalidArgument(_))),
                "{commands} commands in {length} bytes"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// One command of each type with its required fields, and the optional fields it may carry.
const COMMANDS: [(&str, &[&str]); 24] = [
    (r#"{"type":"containerCreate","kind":"map"}"#, &[]),
    (
        r#"{"type":"cellAssign","target":{"type":"root"},"value":{"type":"string","value":"v"}}"#,
        &["basis"],
    ),
    (
        r#"{"type":"countAdd","target":{"type":"root"},"delta":"1"}"#,
        &[],
    ),
    (
        r#"{"type":"setAdd","target":{"type":"root"},"value":{"type":"string","value":"v"}}"#,
        &[],
    ),
    (
        r#"{"type":"setRetract","target":{"type":"root"},"value":{"type":"string","value":"v"}}"#,
        &[],
    ),
    (
        r#"{"type":"mapAssign","target":{"type":"root"},"key":"a","value":{"type":"string","value":"v"}}"#,
        &["basis"],
    ),
    (
        r#"{"type":"mapRetract","target":{"type":"root"},"key":"a"}"#,
        &[],
    ),
    (
        r#"{"type":"cellRequire","target":{"type":"root"},"holds":"operation"}"#,
        &["evidence"],
    ),
    (
        r#"{"type":"mapRequire","target":{"type":"root"},"key":"a","holds":"operation"}"#,
        &["evidence"],
    ),
    (
        r#"{"type":"setRequire","target":{"type":"root"},"value":{"type":"string","value":"v"},"holds":"operation"}"#,
        &["evidence"],
    ),
    (
        r#"{"type":"treeRequire","target":{"type":"root"},"node":{"bytes":"AAECAw==","key":"k"},"holds":"operation"}"#,
        &["evidence"],
    ),
    (
        r#"{"type":"sequenceRequire","target":{"type":"root"},"element":{"bytes":"AAECAw==","key":"k"},"holds":"operation"}"#,
        &["evidence"],
    ),
    (
        r#"{"type":"sequenceRangeRequire","target":{"type":"root"},"from":{"bytes":"AAECAw==","key":"k"},"to":{"bytes":"AAECAw==","key":"k"},"holds":"members","members":[{"bytes":"AAECAw==","key":"k"}]}"#,
        &[],
    ),
    (
        r#"{"type":"textRangeRequire","target":{"type":"root"},"from":{"bytes":"AAECAw==","key":"k"},"to":{"bytes":"AAECAw==","key":"k"},"holds":"members","members":[{"operationId":{"bytes":"AAECAw==","key":"k"},"scalarOffset":0}]}"#,
        &[],
    ),
    (
        r#"{"type":"sequenceInsert","target":{"type":"root"},"anchor":{"type":"end"},"value":{"type":"string","value":"v"}}"#,
        &[],
    ),
    (
        r#"{"type":"sequenceMove","target":{"type":"root"},"element":{"type":"slot","slot":0},"anchor":{"type":"start"}}"#,
        &[],
    ),
    (
        r#"{"type":"sequenceRetract","target":{"type":"root"},"element":{"type":"slot","slot":0}}"#,
        &[],
    ),
    (
        r#"{"type":"treeInsert","target":{"type":"root"},"anchor":{"type":"end"},"value":{"type":"string","value":"v"}}"#,
        &["parent"],
    ),
    (
        r#"{"type":"treeMove","target":{"type":"root"},"node":{"type":"slot","slot":0},"anchor":{"type":"end"}}"#,
        &["parent"],
    ),
    (
        r#"{"type":"treeRetract","target":{"type":"root"},"node":{"type":"slot","slot":0}}"#,
        &[],
    ),
    (
        r#"{"type":"textInsert","target":{"type":"root"},"anchor":{"type":"start"},"text":"a"}"#,
        &[],
    ),
    (
        r#"{"type":"textMarkAssign","target":{"type":"root"},"scalars":[{"ref":{"type":"slot","slot":0},"count":1}],"key":"bold","value":{"type":"string","value":"v"},"affinity":{"start":"fixed","end":"fixed"}}"#,
        &["basis"],
    ),
    (
        r#"{"type":"textRetract","target":{"type":"root"},"scalars":[{"ref":{"type":"slot","slot":0},"count":1}]}"#,
        &[],
    ),
    (
        r#"{"type":"textMarkRetract","target":{"type":"root"},"scalars":[{"ref":{"type":"slot","slot":0},"count":1}],"key":"bold","affinity":{"start":"fixed","end":"fixed"}}"#,
        &[],
    ),
];

/// Every command a plan spells decodes as the variant its `type` names, whatever optional fields
/// it carries and whichever kind of value it assigns, and the same command with a field its variant does not name is refused as an
/// invalid argument: the hand decoder knows each variant and each variant's fields.
#[test]
fn every_command_decodes_by_its_type_and_refuses_a_field_it_does_not_name() {
    use serde_json::{json, Value};
    let commands: Vec<(Value, &[&str])> = COMMANDS
        .iter()
        .map(|(command, optional)| (serde_json::from_str(command).expect("command"), *optional))
        .collect();
    hegel::Hegel::new(move |tc: hegel::TestCase| {
        let (command, optional) = &commands[tc.draw(gs::integers::<usize>().max_value(commands.len() - 1))];
        let mut command = command.clone();
        if command.get("value").is_some() {
            let values = [
                json!({"type": "null"}),
                json!({"type": "boolean", "value": true}),
                json!({"type": "string", "value": "v"}),
                json!({"type": "integer", "value": "-3"}),
                json!({"type": "float", "bits": "4607182418800017408"}),
                json!({"type": "bytes", "base64": "AAE="}),
                json!({"type": "array", "items": [{"type": "null"}, {"type": "string", "value": "w"}]}),
                json!({"type": "object", "entries": [{"key": "k", "value": {"type": "null"}}]}),
            ];
            command["value"] = values[tc.draw(gs::integers::<usize>().max_value(values.len() - 1))].clone();
        }
        command["slot"] = json!(tc.draw(gs::integers::<u32>().max_value(255)));
        for field in *optional {
            if tc.draw(gs::booleans()) {
                command[*field] = match *field {
                    "basis" => json!("basis"),
                    "parent" => json!({"type": "slot", "slot": 0}),
                    _ => json!({"bytes": "AAECAw==", "key": "k"}),
                };
            }
        }
        let plan = |command: &Value| {
            MergeAuthorPlan::from_json(&json!({"commands": [command], "result": {"type": "null"}}).to_string())
        };
        if let Err(error) = plan(&command) {
            panic!("{command}: {error}");
        }
        command["extra"] = json!(tc.draw(gs::booleans()));
        assert!(
            matches!(plan(&command), Err(StorageError::InvalidArgument(_))),
            "{command}"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}
