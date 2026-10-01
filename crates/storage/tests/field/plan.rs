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
