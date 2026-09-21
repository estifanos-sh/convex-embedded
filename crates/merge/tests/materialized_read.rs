#[path = "support/protocol.rs"]
mod protocol;

use protocol::Scenario;
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::PathBuf,
};

use merge::{
    engine::{ContainerActivity, Engine, MaterializedPositionAnchor},
    protocol::{CanonicalValue, ContainerKind, Operation},
    token::{PositionAffinity, PositionKind},
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    sources: Vec<Source>,
    bounds: Bounds,
    reads: Vec<Read>,
    #[serde(rename = "containerActivity")]
    container_activity: Vec<Activity>,
    #[serde(rename = "textPagination")]
    text_pagination: Vec<TextPagination>,
    #[serde(rename = "positionedLists")]
    positioned_lists: Vec<PositionedList>,
    #[serde(rename = "positionLocates")]
    position_locates: Vec<PositionLocate>,
    #[serde(rename = "positionRefusals")]
    position_refusals: Vec<String>,
    #[serde(rename = "positionIndex")]
    position_index: PositionIndex,
    #[serde(rename = "selectorShapes")]
    selector_shapes: SelectorShapes,
    #[serde(rename = "identityKinds")]
    identity_kinds: IdentityKinds,
    #[serde(rename = "groupVisibility")]
    group_visibility: GroupVisibility,
    deferred: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    scenario: String,
    delivery: Vec<String>,
    #[serde(rename = "fieldLineageKeyHex")]
    field_lineage_key_hex: String,
    epoch: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounds {
    #[serde(rename = "maximumPageItems")]
    maximum_page_items: usize,
    #[serde(rename = "maximumEncodedBytes")]
    maximum_encoded_bytes: usize,
    #[serde(rename = "maximumValueBytes")]
    maximum_value_bytes: usize,
    codec: CodecSource,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodecSource {
    source: String,
    pointer: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    name: String,
    source: String,
    #[serde(rename = "containerId")]
    container_id: String,
    kind: String,
    method: String,
    selector: Value,
    expected: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Activity {
    source: String,
    #[serde(rename = "containerId")]
    container_id: String,
    kind: String,
    expected: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextPagination {
    name: String,
    source: String,
    #[serde(rename = "containerId")]
    container_id: String,
    #[serde(rename = "numItems")]
    num_items: usize,
    #[serde(rename = "expectedPages")]
    expected_pages: Vec<TextPage>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextPage {
    text: String,
    #[serde(rename = "scalarIds")]
    scalar_ids: Vec<String>,
    #[serde(rename = "isDone")]
    is_done: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionedList {
    name: String,
    source: String,
    #[serde(rename = "containerId")]
    container_id: String,
    kind: String,
    #[serde(rename = "parentNodeId")]
    parent_node_id: Option<String>,
    position: Position,
    #[serde(rename = "expectedIds")]
    expected_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Position {
    affinity: String,
    anchor: String,
    #[serde(rename = "anchorId")]
    anchor_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionLocate {
    name: String,
    source: String,
    #[serde(rename = "containerId")]
    container_id: String,
    kind: String,
    #[serde(rename = "parentNodeId")]
    parent_node_id: Option<String>,
    position: Position,
    #[serde(rename = "expectedIndex")]
    expected_index: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionIndex {
    encoding: String,
    maximum: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectorShapes {
    #[serde(rename = "textGet")]
    text_get: String,
    #[serde(rename = "textMarkGetAndList")]
    text_mark_get_and_list: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityKinds {
    #[serde(rename = "registerOperation")]
    register_operation: String,
    #[serde(rename = "mapOperation")]
    map_operation: String,
    #[serde(rename = "containerReference")]
    container_reference: String,
    #[serde(rename = "sequenceElement")]
    sequence_element: String,
    #[serde(rename = "sequencePlacement")]
    sequence_placement: String,
    #[serde(rename = "treeNode")]
    tree_node: String,
    #[serde(rename = "treePlacement")]
    tree_placement: String,
    #[serde(rename = "textScalar")]
    text_scalar: String,
    #[serde(rename = "textMarkOperation")]
    text_mark_operation: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GroupVisibility {
    target: String,
    cases: Vec<GroupVisibilityCase>,
    winner: String,
    unknown: Option<serde_json::Value>,
    cross_scope: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupVisibilityCase {
    name: String,
    expected: bool,
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn read(path: &str) -> Vec<u8> {
    fs::read(corpus().join(path)).unwrap_or_else(|error| panic!("cannot read {path}: {error}"))
}

fn fixture() -> Fixture {
    serde_json::from_slice(&read("binding/materialized-read.json"))
        .expect("materialized read fixture strictly decodes")
}

fn engine(source: &Source) -> Engine {
    let scenario =
        Scenario::decode_json(&read(&source.scenario)).expect("source scenario is valid");
    assert_eq!(scenario.epoch, source.epoch);
    let mut engine = Engine::new(&scenario.epoch, &scenario.containers).expect("engine opens");
    for group_id in &source.delivery {
        let group = scenario
            .groups
            .iter()
            .find(|group| &group.id == group_id)
            .expect("delivery group exists");
        engine.deliver(group).expect("delivery merges");
    }
    engine
}

fn canonical(value: &Value) -> CanonicalValue {
    serde_json::from_value(value.clone()).expect("expected value is canonical")
}

#[test]
fn production_engine_serves_every_declared_identity_bearing_read() {
    let fixture = fixture();
    assert_contract(&fixture);
    let engines: HashMap<_, _> = fixture
        .sources
        .iter()
        .map(|source| (source.name.clone(), engine(source)))
        .collect();

    for read in &fixture.reads {
        assert_read(&engines[&read.source], read);
    }
    for activity in &fixture.container_activity {
        assert_activity(&engines[&activity.source], activity);
    }
    for pagination in &fixture.text_pagination {
        assert_text_pagination(&engines[&pagination.source], pagination);
    }
    for read in &fixture.positioned_lists {
        assert_positioned_list(&engines[&read.source], read);
    }
    for locate in &fixture.position_locates {
        assert_position_locate(&engines[&locate.source], locate);
    }
}

#[test]
fn plain_text_materialization_keeps_every_visible_scalar_identity_and_value() {
    let fixture = fixture();
    let engines: HashMap<_, _> = fixture
        .sources
        .iter()
        .map(|source| (source.name.clone(), engine(source)))
        .collect();
    let mut containers = BTreeSet::new();
    for read in &fixture.reads {
        if read.kind == "text" {
            containers.insert((&read.source, &read.container_id));
        }
    }
    for page in &fixture.text_pagination {
        containers.insert((&page.source, &page.container_id));
    }
    for read in &fixture.positioned_lists {
        if read.kind == "text" {
            containers.insert((&read.source, &read.container_id));
        }
    }
    for locate in &fixture.position_locates {
        if locate.kind == "text" {
            containers.insert((&locate.source, &locate.container_id));
        }
    }
    for (source, container) in containers {
        assert_plain_text_matches_rich(
            &engines[source],
            container,
            &format!("{source}:{container}"),
        );
    }

    let scenario = Scenario::decode_json(&read("cases/text/marks-concurrent-visibility.json"))
        .expect("concurrent visibility scenario");
    for delivery in scenario
        .deliveries
        .iter()
        .chain(scenario.prefixes.iter().map(|prefix| &prefix.delivery))
    {
        let mut engine = Engine::new(&scenario.epoch, &scenario.containers).expect("engine opens");
        for group_id in delivery {
            let group = scenario
                .groups
                .iter()
                .find(|group| &group.id == group_id)
                .expect("delivery group exists");
            engine.deliver(group).expect("delivery merges");
        }
        assert_plain_text_matches_rich(&engine, "body", &scenario.name);
    }
}

#[test]
fn rich_text_materialization_preserves_every_protocol_mark_window() {
    for case in [
        "cases/text/marks.json",
        "cases/text/marks-affinity.json",
        "cases/text/marks-author-retraction.json",
        "cases/text/marks-concurrent-visibility.json",
        "cases/text/marks-document-start.json",
    ] {
        let scenario = Scenario::decode_json(&read(case)).expect("mark scenario");
        for (delivery, expected) in scenario
            .deliveries
            .iter()
            .map(|delivery| (delivery, &scenario.expected))
            .chain(
                scenario
                    .prefixes
                    .iter()
                    .map(|prefix| (&prefix.delivery, &prefix.expected)),
            )
        {
            let mut engine =
                Engine::new(&scenario.epoch, &scenario.containers).expect("engine opens");
            for group_id in delivery {
                let group = scenario
                    .groups
                    .iter()
                    .find(|group| &group.id == group_id)
                    .expect("delivery group exists");
                engine.deliver(group).expect("delivery merges");
            }
            assert_eq!(
                materialized_text_value(&engine, "body"),
                expected["body"],
                "{case}: {delivery:?}"
            );
        }
    }
}

fn assert_plain_text_matches_rich(engine: &Engine, container: &str, name: &str) {
    let rich = engine
        .materialized()
        .text(container)
        .expect("active text container");
    let plain = engine
        .materialized()
        .plain_text(container)
        .expect("active text container");
    assert!(plain.iter().all(|scalar| scalar.marks.is_empty()));
    assert_eq!(
        plain
            .iter()
            .map(|scalar| {
                (
                    &scalar.scalar_id,
                    &scalar.production_scalar_id,
                    scalar.value,
                )
            })
            .collect::<Vec<_>>(),
        rich.iter()
            .map(|scalar| {
                (
                    &scalar.scalar_id,
                    &scalar.production_scalar_id,
                    scalar.value,
                )
            })
            .collect::<Vec<_>>(),
        "{name}"
    );
}

fn materialized_text_value(engine: &Engine, container: &str) -> Value {
    let scalars = engine
        .materialized()
        .text(container)
        .expect("active text container");
    let text: String = scalars.iter().map(|scalar| scalar.value).collect();
    let scalar_ids: Vec<_> = scalars
        .iter()
        .map(|scalar| scalar.scalar_id.clone())
        .collect();
    let marks = scalars
        .iter()
        .flat_map(|scalar| {
            scalar.marks.iter().map(|mark| {
                serde_json::json!({
                    "item": scalar.scalar_id,
                    "key": mark.key,
                    "value": mark.value,
                })
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({ "kind": "text", "text": text, "scalars": scalar_ids, "marks": marks })
}

fn assert_contract(fixture: &Fixture) {
    assert_eq!(fixture.sources.len(), 11);
    assert!(fixture
        .sources
        .iter()
        .all(|source| source.field_lineage_key_hex.len() == 64));
    assert_eq!(fixture.bounds.maximum_page_items, 64);
    assert_eq!(fixture.bounds.maximum_encoded_bytes, 262_144);
    assert_eq!(fixture.bounds.maximum_value_bytes, 196_608);
    assert_eq!(fixture.bounds.codec.source, "binding/behavior.json");
    assert_eq!(fixture.bounds.codec.pointer, "/pageEncoding");
    assert_eq!(
        (
            fixture.identity_kinds.map_operation.as_str(),
            fixture.identity_kinds.register_operation.as_str(),
            fixture.identity_kinds.container_reference.as_str(),
            fixture.identity_kinds.sequence_element.as_str(),
            fixture.identity_kinds.sequence_placement.as_str(),
            fixture.identity_kinds.tree_node.as_str(),
            fixture.identity_kinds.tree_placement.as_str(),
            fixture.identity_kinds.text_scalar.as_str(),
            fixture.identity_kinds.text_mark_operation.as_str(),
        ),
        (
            "operation",
            "operation",
            "container",
            "element",
            "position:sequence",
            "node",
            "position:tree",
            "scalar",
            "operation"
        )
    );
    assert_eq!(
        fixture.deferred,
        [
            "position.capture",
            "change.list",
            "refusal.get",
            "refusal.list"
        ]
    );
    assert_eq!(fixture.position_index.encoding, "unsigned-decimal-u64");
    assert_eq!(fixture.position_index.maximum, u64::MAX.to_string());
    assert_eq!(fixture.selector_shapes.text_get, "scalar-identity");
    assert_eq!(
        fixture.selector_shapes.text_mark_get_and_list,
        ["operationId", "scalarOffset"]
    );
    assert_eq!(
        fixture.group_visibility.target,
        "ordinary-same-scope-group-token"
    );
    assert_eq!(
        fixture.group_visibility.winner,
        "highest-priority-actor-scoped-control"
    );
    assert_eq!(fixture.group_visibility.unknown, None);
    assert_eq!(fixture.group_visibility.cross_scope, "refused");
    assert_eq!(
        fixture
            .group_visibility
            .cases
            .iter()
            .map(|case| (case.name.as_str(), case.expected))
            .collect::<Vec<_>>(),
        [
            ("uncontrolled", true),
            ("winning-hidden-control", false),
            ("winning-visible-control", true),
        ]
    );
    assert_eq!(
        fixture.position_refusals,
        [
            "field-lineage-mismatch",
            "stale-epoch",
            "container-mismatch",
            "kind-mismatch",
            "tree-parent-mismatch",
            "unknown-anchor"
        ]
    );
}

fn assert_activity(engine: &Engine, activity: &Activity) {
    assert!(matches!(activity.kind.as_str(), "map" | "tree" | "text"));
    let expected = match activity.expected.as_deref() {
        Some("active") => Some(ContainerActivity::Active),
        Some("dormant") => Some(ContainerActivity::Dormant),
        None => None,
        Some(other) => panic!("unknown activity {other}"),
    };
    assert_eq!(
        engine.container(&activity.container_id).activity(),
        expected
    );
}

fn assert_text_pagination(engine: &Engine, pagination: &TextPagination) {
    let scalars = engine
        .materialized()
        .text(&pagination.container_id)
        .expect("active paginated text");
    let expected_text: String = pagination
        .expected_pages
        .iter()
        .map(|page| page.text.as_str())
        .collect();
    let expected_scalars: Vec<_> = pagination
        .expected_pages
        .iter()
        .flat_map(|page| page.scalar_ids.iter().cloned())
        .collect();
    assert_eq!(
        scalars
            .iter()
            .map(|scalar| scalar.value)
            .collect::<String>(),
        expected_text,
        "{}",
        pagination.name
    );
    assert_eq!(
        scalars
            .into_iter()
            .map(|scalar| scalar.scalar_id)
            .collect::<Vec<_>>(),
        expected_scalars,
        "{}",
        pagination.name
    );
    for (index, page) in pagination.expected_pages.iter().enumerate() {
        assert!(page.scalar_ids.len() <= pagination.num_items);
        assert_eq!(page.is_done, index + 1 == pagination.expected_pages.len());
    }
}

fn assert_position_locate(engine: &Engine, locate: &PositionLocate) {
    let (kind, affinity, anchor) = position_parts(&locate.kind, &locate.position);
    let index = engine
        .materialized()
        .position_index(
            &locate.container_id,
            locate.parent_node_id.as_deref(),
            kind,
            affinity,
            anchor,
        )
        .expect("position locates")
        .expect("ordered container is active");
    assert_eq!(index.to_string(), locate.expected_index, "{}", locate.name);
}

fn assert_positioned_list(engine: &Engine, read: &PositionedList) {
    let (kind, affinity, anchor) = position_parts(&read.kind, &read.position);
    let index = engine
        .materialized()
        .position_index(
            &read.container_id,
            read.parent_node_id.as_deref(),
            kind,
            affinity,
            anchor,
        )
        .expect("position resolves")
        .expect("container is active");
    let actual: Vec<String> = match kind {
        PositionKind::Sequence => engine
            .materialized()
            .sequence(&read.container_id)
            .expect("sequence is active")
            .into_iter()
            .skip(index)
            .map(|entry| entry.element_id)
            .collect(),
        PositionKind::Text => engine
            .materialized()
            .text(&read.container_id)
            .expect("text is active")
            .into_iter()
            .skip(index)
            .map(|entry| entry.scalar_id)
            .collect(),
        PositionKind::Tree => engine
            .materialized()
            .tree(&read.container_id)
            .expect("tree materializes")
            .expect("tree is active")
            .into_iter()
            .filter(|entry| entry.parent_node_id == read.parent_node_id)
            .skip(index)
            .map(|entry| entry.node_id)
            .collect(),
    };
    assert_eq!(actual, read.expected_ids, "{}", read.name);
}

fn position_parts<'a>(
    kind: &str,
    position: &'a Position,
) -> (
    PositionKind,
    PositionAffinity,
    MaterializedPositionAnchor<'a>,
) {
    let kind = match kind {
        "sequence" => PositionKind::Sequence,
        "text" => PositionKind::Text,
        "tree" => PositionKind::Tree,
        other => panic!("unknown positioned-list kind {other}"),
    };
    let affinity = match position.affinity.as_str() {
        "left" => PositionAffinity::Left,
        "right" => PositionAffinity::Right,
        other => panic!("unknown position affinity {other}"),
    };
    let anchor = match position.anchor.as_str() {
        "start" => {
            assert!(position.anchor_id.is_none());
            MaterializedPositionAnchor::Start
        }
        "end" => {
            assert!(position.anchor_id.is_none());
            MaterializedPositionAnchor::End
        }
        "position" => MaterializedPositionAnchor::Position(
            position.anchor_id.as_deref().expect("position anchor id"),
        ),
        "scalar" => MaterializedPositionAnchor::Scalar(
            position.anchor_id.as_deref().expect("scalar anchor id"),
        ),
        other => panic!("unknown position anchor {other}"),
    };
    (kind, affinity, anchor)
}

fn assert_read(engine: &Engine, read: &Read) {
    match read.kind.as_str() {
        "register" => assert_register_read(engine, read),
        "count" => assert_count_read(engine, read),
        "set" => assert_set_read(engine, read),
        "map" => assert_map_read(engine, read),
        "sequence" => assert_sequence_read(engine, read),
        "tree" => assert_tree_read(engine, read),
        "text" => assert_text_read(engine, read),
        other => panic!("unexecuted read {} for kind {other}", read.name),
    }
}

fn assert_register_read(engine: &Engine, read: &Read) {
    assert_eq!(read.method, "get");
    let entry = engine
        .materialized()
        .register(&read.container_id)
        .expect("active register")
        .expect("assigned register");
    assert_eq!(entry.operation_id, read.expected["operationId"]);
    assert_eq!(entry.value, canonical(&read.expected["value"]));
}

fn assert_count_read(engine: &Engine, read: &Read) {
    assert_eq!(read.method, "get");
    let value = engine
        .materialized()
        .count(&read.container_id)
        .expect("active count");
    assert_eq!(value, read.expected["value"]);
}

fn assert_set_read(engine: &Engine, read: &Read) {
    let values = engine
        .materialized()
        .set(&read.container_id)
        .expect("active set");
    match read.method.as_str() {
        "has" => {
            let present = values.contains(&canonical(&read.selector["value"]));
            assert_eq!(present, read.expected["present"]);
        }
        "list" => assert_eq!(
            serde_json::to_value(values).unwrap(),
            read.expected["values"]
        ),
        method => panic!("unexecuted set read {method}"),
    }
}

fn assert_map_read(engine: &Engine, read: &Read) {
    let entries = engine
        .materialized()
        .map(&read.container_id)
        .expect("active map");
    match read.method.as_str() {
        "get" => {
            let key = read.selector["key"].as_str().expect("map key");
            let entry = entries
                .into_iter()
                .find(|entry| entry.key == key)
                .expect("map entry");
            assert_eq!(entry.key, read.expected["key"]);
            assert_eq!(entry.operation_id, read.expected["operationId"]);
            assert_eq!(entry.value, canonical(&read.expected["value"]));
        }
        "list" => {
            let keys: Vec<_> = entries.into_iter().map(|entry| entry.key).collect();
            assert_eq!(serde_json::to_value(keys).unwrap(), read.expected["items"]);
        }
        method => panic!("unexecuted map read {method}"),
    }
}

fn assert_sequence_read(engine: &Engine, read: &Read) {
    let entries = engine
        .materialized()
        .sequence(&read.container_id)
        .expect("active sequence");
    match read.method.as_str() {
        "get" => {
            let element_id = read.selector["elementId"].as_str().expect("element id");
            let entry = entries
                .into_iter()
                .find(|entry| entry.element_id == element_id)
                .expect("sequence entry");
            assert_eq!(entry.element_id, read.expected["elementId"]);
            assert_eq!(entry.position_id, read.expected["positionId"]);
            assert_eq!(entry.value, canonical(&read.expected["value"]));
        }
        "list" => {
            let identities: Vec<_> = entries
                .into_iter()
                .map(|entry| {
                    serde_json::json!({
                        "elementId": entry.element_id,
                        "positionId": entry.position_id,
                    })
                })
                .collect();
            assert_eq!(
                serde_json::to_value(identities).unwrap(),
                read.expected["entries"]
            );
        }
        method => panic!("unexecuted sequence read {method}"),
    }
}

fn assert_tree_read(engine: &Engine, read: &Read) {
    let entries = engine
        .materialized()
        .tree(&read.container_id)
        .expect("tree state is representable")
        .expect("active tree");
    match read.method.as_str() {
        "get" => {
            let node_id = read.selector["nodeId"].as_str().expect("tree node id");
            let entry = entries
                .into_iter()
                .find(|entry| entry.node_id == node_id)
                .expect("tree entry");
            assert_eq!(entry.node_id, read.expected["nodeId"]);
            assert_eq!(entry.parent_node_id, None);
            assert_eq!(entry.position_id, read.expected["positionId"]);
            assert_eq!(entry.value, canonical(&read.expected["value"]));
        }
        "list" => {
            let parent = read.selector["parentNodeId"].as_str();
            let nodes: Vec<_> = entries
                .into_iter()
                .filter(|entry| entry.parent_node_id.as_deref() == parent)
                .map(|entry| entry.node_id)
                .collect();
            assert_eq!(
                serde_json::to_value(nodes).unwrap(),
                read.expected["nodeIds"]
            );
        }
        method => panic!("unexecuted tree read {method}"),
    }
}

fn assert_text_read(engine: &Engine, read: &Read) {
    let scalars = engine
        .materialized()
        .text(&read.container_id)
        .expect("active text");
    match read.method.as_str() {
        "get" => {
            let scalar_id = read.selector["scalarId"].as_str().expect("scalar id");
            let scalar = scalars
                .into_iter()
                .find(|scalar| scalar.scalar_id == scalar_id)
                .expect("text scalar");
            assert_eq!(scalar.scalar_id, read.expected["scalarId"]);
            assert_eq!(scalar.value.to_string(), read.expected["value"]);
        }
        "list" => {
            let text: String = scalars.iter().map(|scalar| scalar.value).collect();
            let ids: Vec<_> = scalars.into_iter().map(|scalar| scalar.scalar_id).collect();
            assert_eq!(text, read.expected["text"]);
            assert_eq!(
                serde_json::to_value(ids).unwrap(),
                read.expected["scalarIds"]
            );
        }
        "mark.get" => assert_text_mark_get(scalars, read),
        "mark.list" => assert_text_mark_list(scalars, read),
        method => panic!("unexecuted text read {method}"),
    }
}

fn assert_text_mark_get(scalars: Vec<merge::engine::MaterializedTextScalar>, read: &Read) {
    let scalar_id = read.selector["scalarId"].as_str().expect("scalar id");
    let key = read.selector["key"].as_str().expect("mark key");
    let mark = scalars
        .into_iter()
        .find(|scalar| scalar.scalar_id == scalar_id)
        .expect("text scalar")
        .marks
        .into_iter()
        .find(|mark| mark.key == key)
        .expect("text mark");
    assert_eq!(mark.key, read.expected["key"]);
    assert_eq!(mark.operation_id, read.expected["operationId"]);
    assert_eq!(mark.value, canonical(&read.expected["value"]));
}

fn assert_text_mark_list(scalars: Vec<merge::engine::MaterializedTextScalar>, read: &Read) {
    let scalar_id = read.selector["scalarId"].as_str().expect("scalar id");
    let keys: Vec<_> = scalars
        .into_iter()
        .find(|scalar| scalar.scalar_id == scalar_id)
        .expect("text scalar")
        .marks
        .into_iter()
        .map(|mark| mark.key)
        .collect();
    assert_eq!(serde_json::to_value(keys).unwrap(), read.expected["keys"]);
}

#[test]
fn every_registered_tree_cycle_keeps_a_real_selected_placement() {
    let manifest: Value = serde_json::from_slice(&read("manifest.json")).expect("manifest JSON");
    let paths = manifest["cases"].as_array().expect("case manifest");
    let mut checked = 0;
    for path in paths {
        let path = path["path"].as_str().expect("case path");
        if !path.starts_with("cases/tree/") {
            continue;
        }
        let scenario = Scenario::decode_json(&read(path)).expect("registered tree scenario");
        let tree_ids: Vec<_> = scenario
            .containers
            .iter()
            .filter(|container| container.kind == ContainerKind::Tree)
            .map(|container| container.id.clone())
            .chain(scenario.groups.iter().flat_map(|group| {
                group
                    .operations
                    .iter()
                    .filter_map(|operation| match operation {
                        Operation::ContainerCreate {
                            id,
                            kind: ContainerKind::Tree,
                            ..
                        } => Some(id.clone()),
                        _ => None,
                    })
            }))
            .collect();
        for delivery in &scenario.deliveries {
            let engine = engine(&Source {
                name: "cycle".to_owned(),
                scenario: path.to_owned(),
                delivery: delivery.clone(),
                field_lineage_key_hex: String::new(),
                epoch: scenario.epoch.clone(),
            });
            for tree_id in &tree_ids {
                let Some(entries) = engine
                    .materialized()
                    .tree(tree_id)
                    .expect("admitted tree has selected placements")
                else {
                    continue;
                };
                for entry in entries {
                    assert!(!entry.position_id.is_empty());
                    checked += 1;
                }
            }
        }
    }
    assert!(
        checked > 0,
        "tree cycle corpus did not exercise any rendered node"
    );
}
