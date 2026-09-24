//! The semantic-invalid corpus carries the production frames each readable group encodes to, so
//! every ingest path in both languages is driven by the same bytes. The shipped encoder is the one
//! translation; this test keeps the recorded frames equal to it. `MERGE_CORPUS_WRITE=1` rewrites
//! them after a deliberate corpus change.

use std::collections::{BTreeMap, HashMap};
use std::{fs, path::PathBuf};

use merge::bytes::hex;
use merge::checkpoint::{actor_clock_root, context_digest, ActorClockLeaf, CausalScope};
use merge::protocol::{ContainerKind, Group, MarkBoundaryAffinity, Operation, TextMarkAffinity};
use merge::{encode_group, AuthoredOperation, GroupHeader};
use serde_json::{json, Value};

const FILES: [&str; 3] = [
    "admission.json",
    "cross-reference-and-authoring.json",
    "group-structure.json",
];

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge/invalid/semantic")
}

fn protocol() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

/// A fixture actor name as sixteen bytes: its ASCII left-aligned, so name order is byte order.
fn actor(name: &str) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..name.len()].copy_from_slice(name.as_bytes());
    bytes
}

/// Each actor's authored counters numbered from zero in order, as a device numbers them: an
/// actor's first group here is its counter 0 and each later one stands on the one before.
fn counters(case: &Value) -> Counters {
    let mut authored: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for section in ["accepted", "attempt", "corrected", "groups"] {
        for group in groups(case, section) {
            let (Some(actor), Some(counter)) =
                (group["actorId"].as_str(), group["counter"].as_str())
            else {
                continue;
            };
            let counter = counter.parse().expect("counter");
            authored.entry(actor.to_owned()).or_default().push(counter);
        }
    }
    let mut numbered = HashMap::new();
    for (actor, mut held) in authored {
        held.sort_unstable();
        held.dedup();
        for (rank, counter) in held.into_iter().enumerate() {
            numbered.insert((actor.clone(), counter), rank as u64);
        }
    }
    numbered
}

type Counters = HashMap<(String, u64), u64>;

/// `counter` renumbered for `name`, or unchanged for a counter no group of the case authors.
fn renumber(counters: &Counters, name: &str, counter: &str) -> String {
    counter
        .parse::<u64>()
        .ok()
        .and_then(|counter| counters.get(&(name.to_owned(), counter)))
        .map_or_else(|| counter.to_owned(), u64::to_string)
}

/// Every string naming a fixture identity, rewritten to the production spelling the wire decodes
/// (`hex(actor):counter[:ordinal[/offset]]`), and every `actorId` likewise, with counters
/// renumbered by [`counters`]. Payload strings are left alone: only an identity-shaped string or an
/// `actorId` names an actor.
fn rewrite(value: &mut Value, actors: &[String], counters: &Counters) {
    match value {
        Value::String(text) => {
            let Some((name, rest)) = text.split_once(':') else {
                return;
            };
            let identity = rest
                .split([':', '/'])
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            if identity && actors.iter().any(|actor| actor == name) {
                let (counter, tail) = rest.split_at(rest.find([':', '/']).unwrap_or(rest.len()));
                *text = format!(
                    "{}:{}{tail}",
                    hex(&actor(name)),
                    renumber(counters, name, counter)
                );
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| rewrite(item, actors, counters)),
        Value::Object(entries) => {
            let author = entries
                .get("actorId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            for (key, item) in entries.iter_mut() {
                match item {
                    Value::String(name) if key == "actorId" => *name = hex(&actor(name)),
                    Value::String(counter) if key == "counter" => {
                        if let Some(author) = &author {
                            *counter = renumber(counters, author, counter);
                        }
                    }
                    _ => rewrite(item, actors, counters),
                }
            }
        }
        _ => {}
    }
}

/// Every actor the case names: its authors, and the actor of every identity-shaped string.
fn actors(case: &Value) -> Vec<String> {
    fn collect(value: &Value, names: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                if let Some((name, rest)) = text.split_once(':') {
                    let identity = rest
                        .split([':', '/'])
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
                    if identity && !name.is_empty() {
                        names.push(name.to_owned());
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, names)),
            Value::Object(entries) => {
                for (key, item) in entries {
                    match item {
                        Value::String(name) if key == "actorId" => names.push(name.clone()),
                        _ => collect(item, names),
                    }
                }
            }
            _ => {}
        }
    }
    let mut names = Vec::new();
    collect(case, &mut names);
    names.sort();
    names.dedup();
    names
}

fn groups<'a>(case: &'a Value, section: &str) -> Vec<&'a Value> {
    match &case[section] {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        single => vec![single],
    }
}

fn operation_bytes(text: &str) -> Result<[u8; 25], String> {
    let mut parts = text.split(':');
    let (Some(head), Some(counter), Some(ordinal), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(format!("{text} is not an operation identity"));
    };
    let mut out = [0; 25];
    out[..16].copy_from_slice(&merge::bytes::decode_hex_array::<16>(head).map_err(|_| text)?);
    out[16..24].copy_from_slice(&counter.parse::<u64>().map_err(|_| text)?.to_be_bytes());
    out[24] = ordinal.parse().map_err(|_| text)?;
    Ok(out)
}

fn scalar_bytes(text: &str) -> Result<[u8; 27], String> {
    let (operation, offset) = text
        .split_once('/')
        .ok_or_else(|| format!("{text} is not a scalar identity"))?;
    let mut out = [0; 27];
    out[..25].copy_from_slice(&operation_bytes(operation)?);
    out[25..].copy_from_slice(&offset.parse::<u16>().map_err(|_| text)?.to_be_bytes());
    Ok(out)
}

fn group_bytes(text: &str) -> Result<[u8; 24], String> {
    Ok(operation_bytes(&format!("{text}:0"))?[..24]
        .try_into()
        .expect("24 bytes"))
}

const fn kind_tag(kind: ContainerKind) -> u8 {
    match kind {
        ContainerKind::Cell => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

/// `root` is the fixture's root container id; `address` is where a wrapped root lives.
#[derive(Clone, Copy)]
struct Translation<'a> {
    root: &'a str,
    address: Option<&'a str>,
}

impl Translation<'_> {
    fn address(&self, container: &str) -> Result<Option<[u8; 25]>, String> {
        match (container == self.root, self.address) {
            (true, None) => Ok(None),
            (true, Some(wrapped)) => operation_bytes(wrapped).map(Some),
            (false, _) => operation_bytes(container).map(Some),
        }
    }

    fn optional(value: Option<&String>) -> Result<Option<[u8; 25]>, String> {
        value.map(|text| operation_bytes(text)).transpose()
    }

    fn scalars(values: &[String]) -> Result<Vec<[u8; 27]>, String> {
        values.iter().map(|text| scalar_bytes(text)).collect()
    }

    fn affinity(affinity: Option<TextMarkAffinity>) -> TextMarkAffinity {
        affinity.unwrap_or(TextMarkAffinity {
            start: MarkBoundaryAffinity::Fixed,
            end: MarkBoundaryAffinity::Fixed,
        })
    }

    /// The one operation the wire writes for `operation`, or why the wire cannot say it.
    fn operation(&self, operation: &Operation) -> Result<AuthoredOperation, String> {
        let at = |container: &String| self.address(container);
        Ok(match operation {
            Operation::ContainerCreate { kind, .. } => AuthoredOperation::ContainerCreate {
                kind: kind_tag(*kind),
            },
            Operation::CellAssign {
                container_id,
                value,
                ..
            } => AuthoredOperation::CellAssign {
                container: at(container_id)?,
                value: value.clone(),
            },
            Operation::CountAdd {
                container_id,
                delta,
                ..
            } => AuthoredOperation::CountAdd {
                container: at(container_id)?,
                delta: delta.clone(),
            },
            Operation::SetAdd {
                container_id,
                value,
                ..
            } => AuthoredOperation::SetAdd {
                container: at(container_id)?,
                value: value.clone(),
            },
            Operation::SetRetract {
                container_id,
                value,
                ..
            } => AuthoredOperation::SetRetract {
                container: at(container_id)?,
                value: value.clone(),
            },
            Operation::MapAssign {
                container_id,
                key,
                value,
                ..
            } => AuthoredOperation::MapAssign {
                container: at(container_id)?,
                key: key.clone(),
                value: value.clone(),
            },
            Operation::MapRetract {
                container_id, key, ..
            } => AuthoredOperation::MapRetract {
                container: at(container_id)?,
                key: key.clone(),
            },
            Operation::SequenceInsert { .. }
            | Operation::SequenceMove { .. }
            | Operation::SequenceRetract { .. }
            | Operation::TextInsert { .. }
            | Operation::TextRetract { .. }
            | Operation::TextMarkAssign { .. }
            | Operation::TextMarkRetract { .. }
            | Operation::TreeInsert { .. }
            | Operation::TreeMove { .. }
            | Operation::TreeRetract { .. } => return self.ordered(operation),
            Operation::GroupVisibilityAssign {
                group_id, visible, ..
            } => AuthoredOperation::GroupVisibilityAssign {
                group: group_bytes(group_id)?,
                visible: *visible,
            },
        })
    }

    /// The sequence and tree operations, whose references are placements.
    fn ordered(&self, operation: &Operation) -> Result<AuthoredOperation, String> {
        let at = |container: &String| self.address(container);
        Ok(match operation {
            Operation::SequenceInsert {
                id,
                container_id,
                element_id,
                after_position_id,
                value,
            } => {
                if element_id != id {
                    return Err("an insert's element is its own operation on the wire".into());
                }
                AuthoredOperation::SequenceInsert {
                    container: at(container_id)?,
                    after: Self::optional(after_position_id.as_ref())?,
                    value: value.clone(),
                }
            }
            Operation::SequenceMove {
                container_id,
                element_id,
                after_position_id,
                ..
            } => AuthoredOperation::SequenceMove {
                container: at(container_id)?,
                element: operation_bytes(element_id)?,
                after: Self::optional(after_position_id.as_ref())?,
            },
            Operation::SequenceRetract {
                container_id,
                element_id,
                ..
            } => AuthoredOperation::SequenceRetract {
                container: at(container_id)?,
                element: operation_bytes(element_id)?,
            },
            Operation::TextInsert { .. }
            | Operation::TextRetract { .. }
            | Operation::TextMarkAssign { .. }
            | Operation::TextMarkRetract { .. } => return self.text(operation),
            Operation::TreeInsert {
                id,
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                value,
            } => {
                if node_id != id {
                    return Err("an insert's node is its own operation on the wire".into());
                }
                AuthoredOperation::TreeInsert {
                    container: at(container_id)?,
                    parent: Self::optional(parent_node_id.as_ref())?,
                    after: Self::optional(after_position_id.as_ref())?,
                    value: value.clone(),
                }
            }
            Operation::TreeMove {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => AuthoredOperation::TreeMove {
                container: at(container_id)?,
                node: operation_bytes(node_id)?,
                parent: Self::optional(parent_node_id.as_ref())?,
                after: Self::optional(after_position_id.as_ref())?,
            },
            Operation::TreeRetract {
                container_id,
                node_id,
                ..
            } => AuthoredOperation::TreeRetract {
                container: at(container_id)?,
                node: operation_bytes(node_id)?,
            },
            _ => unreachable!("ordered is reached only for sequence and tree operations"),
        })
    }

    /// The text operations, whose references are scalars.
    fn text(&self, operation: &Operation) -> Result<AuthoredOperation, String> {
        let at = |container: &String| self.address(container);
        Ok(match operation {
            Operation::TextInsert {
                container_id,
                after_scalar_id,
                text,
                ..
            } => AuthoredOperation::TextInsert {
                container: at(container_id)?,
                after: after_scalar_id
                    .as_ref()
                    .map(|scalar| scalar_bytes(scalar))
                    .transpose()?,
                text: text.clone(),
            },
            Operation::TextRetract {
                container_id,
                scalar_ids,
                ..
            } => AuthoredOperation::TextRetract {
                container: at(container_id)?,
                scalars: Self::scalars(scalar_ids)?,
            },
            Operation::TextMarkAssign {
                container_id,
                scalar_ids,
                key,
                value,
                affinity,
                ..
            } => AuthoredOperation::TextMarkAssign {
                container: at(container_id)?,
                scalars: Self::scalars(scalar_ids)?,
                key: key.clone(),
                value: value.clone(),
                affinity: Self::affinity(*affinity),
            },
            Operation::TextMarkRetract {
                container_id,
                scalar_ids,
                key,
                affinity,
                ..
            } => AuthoredOperation::TextMarkRetract {
                container: at(container_id)?,
                scalars: Self::scalars(scalar_ids)?,
                key: key.clone(),
                affinity: Self::affinity(*affinity),
            },
            _ => unreachable!("text is reached only for text operations"),
        })
    }
}

/// Each group's causal height over the case's own groups; a dependency the case never states
/// counts as a root, and a cycle is cut where it closes.
fn heights(all: &[Group]) -> HashMap<String, u64> {
    fn visit(
        id: &str,
        by_id: &HashMap<&str, &Group>,
        heights: &mut HashMap<String, u64>,
        open: &mut Vec<String>,
    ) -> u64 {
        if let Some(height) = heights.get(id) {
            return *height;
        }
        if open.iter().any(|seen| seen == id) {
            return 0;
        }
        let Some(group) = by_id.get(id) else {
            return 1;
        };
        open.push(id.to_owned());
        let height = 1 + group
            .dependency_group_ids
            .iter()
            .map(|dependency| visit(dependency, by_id, heights, open))
            .max()
            .unwrap_or(0);
        open.pop();
        heights.insert(id.to_owned(), height);
        height
    }
    let by_id: HashMap<&str, &Group> = all.iter().map(|group| (group.id.as_str(), group)).collect();
    let mut heights = HashMap::new();
    for group in all {
        visit(&group.id, &by_id, &mut heights, &mut Vec::new());
    }
    heights
}

/// The actor clock a group's dependencies close over: per actor, its greatest counter seen.
fn context(group: &Group, all: &[Group], heights: &HashMap<String, u64>) -> Vec<ActorClockLeaf> {
    let by_id: HashMap<&str, &Group> = all.iter().map(|group| (group.id.as_str(), group)).collect();
    let mut seen: BTreeMap<[u8; 16], (u64, u64)> = BTreeMap::new();
    let mut stack: Vec<String> = group.dependency_group_ids.clone();
    let mut visited = Vec::new();
    while let Some(id) = stack.pop() {
        if visited.contains(&id) {
            continue;
        }
        visited.push(id.clone());
        let (head, counter) = id.split_once(':').expect("group identity");
        let actor = merge::bytes::decode_hex_array::<16>(head).expect("rewritten actor");
        let counter: u64 = counter.parse().expect("counter");
        let height = heights.get(&id).copied().unwrap_or(1);
        let entry = seen.entry(actor).or_insert((counter, height));
        if counter > entry.0 {
            *entry = (counter, height);
        }
        if let Some(dependency) = by_id.get(id.as_str()) {
            stack.extend(dependency.dependency_group_ids.iter().cloned());
        }
    }
    seen.into_iter()
        .map(
            |(actor, (through_counter, terminal_height))| ActorClockLeaf {
                actor,
                through_counter,
                terminal_height,
            },
        )
        .collect()
}

/// A frame declaring no operations: the encoder refuses to write one, so it is spelled here.
fn empty_frame(header: &GroupHeader) -> Vec<u8> {
    let mut group_id = [0_u8; 24];
    group_id[..16].copy_from_slice(&header.actor);
    group_id[16..].copy_from_slice(&header.counter.to_be_bytes());
    merge::Prelude {
        declared_bytes: u32::try_from(merge::Prelude::BYTES).expect("prelude length"),
        group_id,
        epoch: header.epoch,
        context_root: header.context_root,
        operation_count: 0,
    }
    .encode()
    .to_vec()
}

fn frame(
    group: &Group,
    all: &[Group],
    heights: &HashMap<String, u64>,
    translation: &Translation<'_>,
) -> Result<String, String> {
    let epoch: u64 = group.epoch.parse().map_err(|_| "epoch")?;
    let leaves = context(group, all, heights);
    let root = actor_clock_root(&leaves).map_err(|error| error.to_string())?;
    let header = GroupHeader {
        actor: merge::bytes::decode_hex_array::<16>(&group.actor_id).map_err(|_| "actor")?,
        counter: group.counter.parse().map_err(|_| "counter")?,
        epoch,
        context_root: context_digest(
            &CausalScope {
                lineage_key: [0; 32],
                epoch,
            },
            &root,
        ),
        context: leaves,
    };
    if group.operations.is_empty() {
        return Ok(hex(&empty_frame(&header)));
    }
    let mut operations = Vec::with_capacity(group.operations.len());
    for (ordinal, operation) in group.operations.iter().enumerate() {
        if operation.id() != format!("{}:{ordinal}", group.id) {
            return Err(format!(
                "{} is not ordinal {ordinal} of its group",
                operation.id()
            ));
        }
        operations.push(translation.operation(operation)?);
    }
    encode_group(&header, &operations)
        .map(|bytes| hex(&bytes))
        .map_err(|error| format!("{error:?}"))
}

/// The case's production frames by section, or why its meaning does not survive the wire.
/// A production field's root kind for a fixture root, and whether the fixture root has to live
/// inside a document because no field is rooted at its kind.
fn field(kind: &str) -> (&'static str, bool) {
    match kind {
        "map" => ("doc", false),
        "text" => ("text", false),
        "count" => ("count", false),
        "set" => ("set", false),
        _ => ("doc", true),
    }
}

/// The group that creates a wrapped fixture root and publishes it at the document's `root` key;
/// every case group stands on it.
fn wrapper(kind: &str, epoch: &str) -> Group {
    let id = format!("{}:0", hex(&actor("fixture")));
    serde_json::from_value(json!({
        "id": id,
        "actorId": hex(&actor("fixture")),
        "counter": "0",
        "epoch": epoch,
        "dependencyGroupIds": [],
        "operations": [
            { "type": "containerCreate", "id": format!("{id}:0"), "kind": kind,
              "owner": { "operationId": format!("{id}:1"), "path": [] } },
            { "type": "mapAssign", "id": format!("{id}:1"), "containerId": "",
              "key": "root", "value": { "type": "container", "containerId": format!("{id}:0"), "kind": kind } },
        ],
    }))
    .expect("wrapper group")
}

/// The case's production frames by section, or why its meaning does not survive the wire. The
/// first section carries the wrapper group when the fixture root has to live inside a document.
fn production(case: &Value, section_names: &[&'static str]) -> Value {
    let names = actors(case);
    let mut rewritten = case.clone();
    rewrite(&mut rewritten, &names, &counters(case));
    let fixture_root = rewritten["containers"][0]["id"]
        .as_str()
        .expect("one root container")
        .to_owned();
    let kind = rewritten["containers"][0]["kind"]
        .as_str()
        .expect("root kind")
        .to_owned();
    let epoch = rewritten["epoch"].as_str().expect("epoch").to_owned();
    let (field_kind, inside) = field(&kind);
    let wrapping = inside.then(|| wrapper(&kind, &epoch));
    let read = |section: &str| -> Vec<Group> {
        groups(&rewritten, section)
            .into_iter()
            .map(|group| {
                let mut group: Group =
                    serde_json::from_value(group.clone()).expect("readable group");
                if let Some(outer) = &wrapping {
                    group.dependency_group_ids.push(outer.id.clone());
                }
                group
            })
            .collect()
    };
    let mut sections: Vec<(&str, Vec<Group>)> = section_names
        .iter()
        .map(|&section| (section, read(section)))
        .collect();
    if let (Some(outer), Some((_, first))) = (&wrapping, sections.first_mut()) {
        first.insert(0, outer.clone());
    }
    let all: Vec<Group> = sections
        .iter()
        .flat_map(|(_, groups)| groups.iter().cloned())
        .collect();
    let heights = heights(&all);
    let inner = wrapping.as_ref().map(|group| format!("{}:0", group.id));
    let translation = Translation {
        root: &fixture_root,
        address: inner.as_deref(),
    };
    let mut out = serde_json::Map::new();
    out.insert("field".to_owned(), Value::String(field_kind.to_owned()));
    for (section, groups) in &sections {
        let mut frames = Vec::new();
        for group in groups {
            let translation = if wrapping.as_ref().is_some_and(|outer| outer.id == group.id) {
                Translation {
                    root: "",
                    address: None,
                }
            } else {
                translation
            };
            match frame(group, &all, &heights, &translation) {
                Ok(frame) => frames.push(Value::String(frame)),
                Err(reason) => return json!({ "unrepresentable": reason }),
            }
        }
        out.insert((*section).to_owned(), Value::Array(frames));
    }
    Value::Object(out)
}

/// Every case's frames, keyed `file/case name`, as the shipped encoder writes them now.
fn encoded() -> Value {
    let mut all = serde_json::Map::new();
    for file in FILES {
        let corpus: Value =
            serde_json::from_slice(&fs::read(directory().join(file)).expect("corpus"))
                .expect("corpus json");
        for case in corpus["cases"].as_array().expect("cases") {
            let name = case["name"].as_str().expect("case name");
            let key = format!("{file}/{name}");
            assert!(
                all.insert(key, production(case, &["accepted", "attempt", "corrected"]))
                    .is_none(),
                "{file}: {name} repeats"
            );
        }
    }
    Value::Object(all)
}

#[test]
fn the_semantic_corpus_carries_the_frames_its_groups_encode_to() {
    let path = directory().join("production.json");
    let expected = encoded();
    if std::env::var_os("MERGE_CORPUS_WRITE").is_some() {
        let mut text = serde_json::to_string_pretty(&expected).expect("json");
        text.push('\n');
        fs::write(&path, text).expect("write frames");
        return;
    }
    let recorded: Value =
        serde_json::from_slice(&fs::read(&path).expect("production.json")).expect("json");
    assert_eq!(recorded, expected);
}

/// Every inert fixture's groups as production frames, keyed by file name, so the device read and
/// the component render the same bytes.
fn inert() -> Value {
    let mut paths: Vec<PathBuf> = fs::read_dir(protocol().join("inert"))
        .expect("inert fixtures")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    let mut all = serde_json::Map::new();
    for path in paths {
        let case: Value = serde_json::from_slice(&fs::read(&path).expect("case")).expect("json");
        let name = path
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned();
        all.insert(name, production(&case, &["groups"]));
    }
    Value::Object(all)
}

#[test]
fn the_inert_fixtures_carry_the_frames_their_groups_encode_to() {
    let path = protocol().join("inert-frames.json");
    let expected = inert();
    if std::env::var_os("MERGE_CORPUS_WRITE").is_some() {
        let mut text = serde_json::to_string_pretty(&expected).expect("json");
        text.push('\n');
        fs::write(&path, text).expect("write frames");
        return;
    }
    let recorded: Value =
        serde_json::from_slice(&fs::read(&path).expect("inert-frames.json")).expect("json");
    assert_eq!(recorded, expected);
}

/// Every semantic case's groups as production frames, keyed by path under `cases/`, with the
/// state the case expects after its full delivery spelled in production identities and keyed as a
/// field holds its root, so the hosted component and the device are held to the case itself.
fn cases() -> Value {
    fn walk(directory: &PathBuf, into: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(directory).expect("case directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, into);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                into.push(path);
            }
        }
    }
    let root = protocol().join("cases");
    let mut paths = Vec::new();
    walk(&root, &mut paths);
    paths.sort();
    let mut all = serde_json::Map::new();
    for path in paths {
        let case: Value = serde_json::from_slice(&fs::read(&path).expect("case")).expect("json");
        let name = path
            .strip_prefix(&root)
            .expect("under cases")
            .to_string_lossy()
            .into_owned();
        if SYMBOLIC_ONLY.contains(&name.as_str()) {
            all.insert(name, json!({ "inadmissible": "actorChain" }));
            continue;
        }
        let mut frames = production(&case, &["groups"]);
        let refused = refusals(&frames);
        if !refused.is_empty() {
            frames =
                json!({ "unrepresentable": format!("the wire refuses {}", refused.join(", ")) });
        }
        if frames.get("unrepresentable").is_none() {
            let mut rewritten = case.clone();
            rewrite(&mut rewritten, &actors(&case), &counters(&case));
            let fixture_root = rewritten["containers"][0]["id"]
                .as_str()
                .expect("root")
                .to_owned();
            let kind = rewritten["containers"][0]["kind"]
                .as_str()
                .expect("kind")
                .to_owned();
            let epoch = rewritten["epoch"].as_str().expect("epoch").to_owned();
            let held = if field(&kind).1 {
                format!("{}:0", wrapper(&kind, &epoch).id)
            } else {
                String::new()
            };
            let mut expected = rewritten["expected"]
                .as_object()
                .expect("expected table")
                .clone();
            let state = expected.remove(&fixture_root).expect("root state");
            expected.insert(held.clone(), state);
            let names = actors(&case);
            let numbered = counters(&case);
            let symbolic = case["expected"].as_object().expect("expected table");
            let mut containers = serde_json::Map::new();
            let expected = expected
                .into_iter()
                .map(|(container, state)| {
                    let mut key = Value::String(container);
                    rewrite(&mut key, &names, &numbered);
                    (key.as_str().expect("key").to_owned(), state)
                })
                .collect::<serde_json::Map<_, _>>();
            for id in symbolic.keys() {
                let production = if *id == fixture_root {
                    held.clone()
                } else {
                    let mut key = Value::String(id.clone());
                    rewrite(&mut key, &names, &numbered);
                    key.as_str().expect("key").to_owned()
                };
                containers.insert(id.clone(), Value::String(production));
            }
            frames["expected"] = Value::Object(expected);
            frames["containers"] = Value::Object(containers);
        }
        all.insert(name, frames);
    }
    Value::Object(all)
}

/// The groups of one encoded history the engine refuses as an actor-chain fork when it is delivered
/// in case order: a semantic case whose same-actor groups do not chain is not a history the wire
/// can carry.
fn refusals(frames: &Value) -> Vec<String> {
    let groups: Vec<Group> = frames["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|frame| {
            let bytes = merge::bytes::decode_hex(frame.as_str().expect("hex")).expect("hex");
            merge::decode_group(&bytes).expect("an encoded frame decodes")
        })
        .collect();
    let Some(first) = groups.first() else {
        return Vec::new();
    };
    let root = [merge::protocol::Container {
        id: String::new(),
        kind: match frames["field"].as_str() {
            Some("text") => ContainerKind::Text,
            Some("count") => ContainerKind::Count,
            Some("set") => ContainerKind::Set,
            _ => ContainerKind::Map,
        },
    }];
    let mut engine = merge::Engine::new(&first.epoch, &root).expect("engine");
    groups
        .iter()
        .filter_map(|group| {
            engine.deliver(group).expect("delivers");
            engine
                .refusal(&group.id)
                .filter(|refusal| *refusal == merge::Refusal::ActorChain)
                .map(|refusal| format!("{} ({refusal:?})", group.id))
        })
        .collect()
}

#[test]
fn the_semantic_cases_carry_the_frames_their_groups_encode_to() {
    let path = protocol().join("cases-frames.json");
    let expected = cases();
    if std::env::var_os("MERGE_CORPUS_WRITE").is_some() {
        let mut text = serde_json::to_string_pretty(&expected).expect("json");
        text.push('\n');
        fs::write(&path, text).expect("write frames");
        return;
    }
    let recorded: Value =
        serde_json::from_slice(&fs::read(&path).expect("cases-frames.json")).expect("json");
    assert_eq!(recorded, expected);
}

/// Cases no replica can receive, held only by the symbolic engines. `marks-hidden-anchor` is the
/// seed-136 history whose hidden anchor once split the frozen mark paths; its groups skip their
/// actors' previous ones, which admission refuses (`actorChain`), and an admissible rebuild no
/// longer reaches the split. It stays a symbolic regression pin, not an admissible history.
const SYMBOLIC_ONLY: [&str; 1] = ["text/marks-hidden-anchor.json"];

/// The Rust engine renders each semantic case from its production frames as the case expects:
/// the translation to the wire changes no meaning.
#[test]
fn the_semantic_cases_render_alike_from_their_production_frames() {
    let mut mismatched = Vec::new();
    for (name, frames) in cases().as_object().expect("frames") {
        if frames.get("inadmissible").is_some() {
            continue;
        }
        let root = match frames["field"].as_str().expect("field") {
            "text" => ContainerKind::Text,
            "count" => ContainerKind::Count,
            "set" => ContainerKind::Set,
            _ => ContainerKind::Map,
        };
        let groups = frames["groups"]
            .as_array()
            .expect("groups")
            .iter()
            .map(|frame| {
                let bytes = merge::bytes::decode_hex(frame.as_str().expect("hex")).expect("hex");
                merge::decode_group(&bytes).expect("group")
            })
            .collect::<Vec<_>>();
        let epoch = groups.first().map_or("1", |group| group.epoch.as_str());
        let mut engine = merge::Engine::new(
            epoch,
            &[merge::protocol::Container {
                id: String::new(),
                kind: root,
            }],
        )
        .expect("engine");
        for group in &groups {
            engine.deliver(group).expect("a production frame delivers");
        }
        let observed = engine.observe();
        let diverges = frames["expected"]
            .as_object()
            .expect("expected")
            .iter()
            .any(|(container, state)| observed.get(container) != Some(state));
        if diverges {
            mismatched.push(name.clone());
        }
    }
    assert!(mismatched.is_empty(), "{mismatched:#?}");
}

#[test]
fn only_same_actor_forks_are_unrepresentable() {
    let all = cases();
    for frames in all.as_object().expect("frames").values() {
        if let Some(reason) = frames["unrepresentable"].as_str() {
            assert!(reason.contains("ActorChain"), "{reason}");
        }
    }
}

#[test]
fn every_accepted_production_frame_decodes() {
    for (name, frames) in encoded().as_object().expect("frames") {
        for frame in frames["accepted"].as_array().into_iter().flatten() {
            let bytes = merge::bytes::decode_hex(frame.as_str().expect("hex")).expect("hex");
            assert!(
                merge::decode_group(&bytes).is_ok(),
                "{name}: an accepted frame must decode"
            );
        }
    }
}

#[test]
fn a_dormant_edit_is_named_once_and_nothing_else_is() {
    for (name, frames) in inert().as_object().expect("frames") {
        let root = match frames["field"].as_str().expect("field") {
            "text" => ContainerKind::Text,
            _ => ContainerKind::Map,
        };
        let mut engine = merge::Engine::new(
            "1",
            &[merge::protocol::Container {
                id: String::new(),
                kind: root,
            }],
        )
        .expect("engine");
        for frame in frames["groups"].as_array().expect("groups") {
            let bytes = merge::bytes::decode_hex(frame.as_str().expect("hex")).expect("hex");
            engine
                .deliver(&merge::decode_group(&bytes).expect("group"))
                .expect("delivered");
        }
        let dormant = engine.materialized().dormant();
        let mut sorted = dormant.clone();
        sorted.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
        sorted.dedup();
        assert_eq!(dormant, sorted, "{name}: sorted and distinct");
        assert_eq!(dormant.is_empty(), name != "dormant-target.json", "{name}");
    }
}
