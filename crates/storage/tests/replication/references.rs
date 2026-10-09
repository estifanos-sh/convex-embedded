//! One id system on a device (AGENTS.md, "References"): a pulled row lands with every id its
//! table's validator types `v.id` rewritten to the device's id for the row or file it names,
//! however deep in objects, arrays, records and unions it sits, while an untyped string is left as
//! it came. A reference to a row not held yet lands as an alias that row adopts when it arrives, so
//! an index over a reference matches by local id whatever order the rows were delivered in, and
//! every localized id maps back to the hosted id a push names.

use std::collections::BTreeMap;

use crate::support;

use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use serde_json::{json, Value};
use storage::{
    AuthoritativeRow, Bound, ColValue, ColumnDef, EmbeddedStore, IdMapping, IdMappingContent,
    IndexDef, ReadSpec, RemoteMember, RemotePageWrite, StoreSchema, TableDef, TablePlacement,
};

const DOCUMENTS: &str = "documents";
const FILES: &str = "_storage";

#[derive(Clone, Debug)]
enum Shape {
    Id(&'static str),
    Text,
    Null,
    Object(Vec<(String, Shape, bool)>),
    Array(Box<Shape>),
    Record(Box<Shape>),
    Union(Vec<Shape>),
}

impl Shape {
    fn draw(tc: &TestCase, depth: u8) -> Self {
        let leaf = depth == 0 || tc.draw(gs::integers::<u8>().max_value(3)) == 0;
        if leaf {
            return match tc.draw(gs::integers::<u8>().max_value(3)) {
                0 | 1 => Self::Id(if tc.draw(gs::booleans()) {
                    DOCUMENTS
                } else {
                    FILES
                }),
                2 => Self::Text,
                _ => Self::Null,
            };
        }
        match tc.draw(gs::integers::<u8>().max_value(3)) {
            0 => {
                let fields = tc.draw(gs::integers::<usize>().min_value(1).max_value(3));
                Self::Object(
                    (0..fields)
                        .map(|at| {
                            (
                                format!("f{at}"),
                                Self::draw(tc, depth - 1),
                                tc.draw(gs::booleans()),
                            )
                        })
                        .collect(),
                )
            }
            1 => Self::Array(Box::new(Self::draw(tc, depth - 1))),
            2 => Self::Record(Box::new(Self::draw(tc, depth - 1))),
            // A union names one id table: two tables' hosted ids cannot be told apart.
            _ => Self::Union(vec![
                Self::Id(DOCUMENTS),
                Self::Object(vec![("inner".to_owned(), Self::draw(tc, depth - 1), false)]),
                Self::Null,
            ]),
        }
    }

    fn validator(&self) -> Value {
        match self {
            Self::Id(table) => json!({ "type": "id", "tableName": table }),
            Self::Text => json!({ "type": "string" }),
            Self::Null => json!({ "type": "null" }),
            Self::Object(fields) => json!({
                "type": "object",
                "value": fields
                    .iter()
                    .map(|(name, shape, optional)| {
                        (
                            name.clone(),
                            json!({ "fieldType": shape.validator(), "optional": optional }),
                        )
                    })
                    .collect::<serde_json::Map<_, _>>(),
            }),
            Self::Array(item) => json!({ "type": "array", "value": item.validator() }),
            Self::Record(value) => json!({
                "type": "record",
                "keys": { "type": "string" },
                "values": { "fieldType": value.validator(), "optional": false },
            }),
            Self::Union(members) => json!({
                "type": "union",
                "value": members.iter().map(Self::validator).collect::<Vec<_>>(),
            }),
        }
    }

    /// A drawn value of this shape, with the pointer, table and hosted id of every reference in it.
    fn value(
        &self,
        tc: &TestCase,
        pool: &Pool,
        at: &str,
        references: &mut Vec<(String, &'static str, String)>,
    ) -> Value {
        match self {
            Self::Id(table) => {
                let id = pool.draw(tc, table);
                references.push((at.to_owned(), table, id.clone()));
                Value::String(id)
            }
            // A string the validator does not type as an id stays as it came, however it looks.
            Self::Text => Value::String(pool.draw(tc, DOCUMENTS)),
            Self::Null => Value::Null,
            Self::Object(fields) => Value::Object(
                fields
                    .iter()
                    .filter(|(_, _, optional)| !optional || tc.draw(gs::booleans()))
                    .map(|(name, shape, _)| {
                        (
                            name.clone(),
                            shape.value(tc, pool, &format!("{at}/{name}"), references),
                        )
                    })
                    .collect(),
            ),
            Self::Array(item) => Value::Array(
                (0..tc.draw(gs::integers::<usize>().max_value(3)))
                    .map(|index| item.value(tc, pool, &format!("{at}/{index}"), references))
                    .collect(),
            ),
            Self::Record(value) => Value::Object(
                (0..tc.draw(gs::integers::<usize>().max_value(2)))
                    .map(|index| {
                        let key = format!("k{index}");
                        let child = value.value(tc, pool, &format!("{at}/{key}"), references);
                        (key, child)
                    })
                    .collect(),
            ),
            Self::Union(members) => {
                let pick = tc.draw(gs::integers::<usize>().max_value(members.len() - 1));
                members[pick].value(tc, pool, at, references)
            }
        }
    }
}

/// The hosted ids a drawn history names: the documents rows and the files.
struct Pool {
    documents: Vec<String>,
    files: Vec<String>,
}

impl Pool {
    fn hosted(tc: &TestCase) -> String {
        tc.draw(
            gs::vecs(gs::sampled_from(
                "0123456789abcdefghjkmnpqrstvwxyz"
                    .chars()
                    .collect::<Vec<char>>(),
            ))
            .min_size(32)
            .max_size(32),
        )
        .into_iter()
        .collect()
    }

    fn draw(&self, tc: &TestCase, table: &str) -> String {
        let ids = if table == FILES {
            &self.files
        } else {
            &self.documents
        };
        ids[tc.draw(gs::integers::<usize>().max_value(ids.len() - 1))].clone()
    }
}

fn schema(nested: &Shape) -> StoreSchema {
    let table = |name: &str, document: Value, indexed: bool| TableDef {
        search_indexes: Vec::new(),
        name: name.into(),
        placement: TablePlacement::Replicated,
        columns: if indexed {
            vec![ColumnDef {
                name: "ref".into(),
                field: None,
            }]
        } else {
            Vec::new()
        },
        merge_fields: Vec::new(),
        document: Some(storage::testkit::validator(document)),
        indexes: if indexed {
            vec![IndexDef {
                name: "by_ref".into(),
                fields: vec!["ref".into()],
                columns: None,
            }]
        } else {
            Vec::new()
        },
    };
    StoreSchema {
        hash: "e".repeat(64),
        tables: vec![
            table(
                DOCUMENTS,
                json!({ "type": "object", "value": { "title": { "fieldType": { "type": "string" }, "optional": false } } }),
                false,
            ),
            table(
                "items",
                Shape::Object(vec![
                    ("ref".to_owned(), Shape::Id(DOCUMENTS), true),
                    ("note".to_owned(), Shape::Text, false),
                    ("nested".to_owned(), nested.clone(), false),
                ])
                .validator(),
                true,
            ),
        ],
    }
}

fn row(table: &str, hosted: &str, value: &Value, clock: f64) -> AuthoritativeRow {
    let mut fields = value.as_object().cloned().unwrap_or_default();
    fields.insert("_id".into(), Value::String(hosted.to_owned()));
    fields.insert("_creationTime".into(), json!(1.0));
    AuthoritativeRow {
        table: table.into(),
        local_document_id: None,
        server_document_id: hosted.into(),
        plain_hash: format!("plain:{clock}"),
        projection_hash: format!("projection:{clock}"),
        current_root_id: None,
        current_node_id: None,
        row: Some(storage::json::decode(Value::Object(fields)).unwrap()),
        logical_clock: Some(clock),
        received_time: 1,
    }
}

fn local(store: &EmbeddedStore, table: &str, hosted: &str) -> String {
    store
        .id()
        .local()
        .read(table, hosted)
        .expect("mapping read")
        .unwrap_or_else(|| panic!("no local id for the referenced {table} {hosted}"))
}

/// One item as the deployment last sent it: its value and the references it holds.
struct Item {
    value: Value,
    references: Vec<(String, &'static str, String)>,
}

/// What the deployment last sent of each row, by hosted id.
#[derive(Default)]
struct Delivered {
    documents: BTreeMap<String, Value>,
    items: BTreeMap<String, Item>,
}

impl Delivered {
    /// Delivers drawn pages of documents and items, each naming drawn rows, held or not.
    fn deliver(&mut self, tc: &TestCase, store: &EmbeddedStore, nested: &Shape, pool: &Pool) {
        let items: Vec<String> = (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)))
            .map(|_| Pool::hosted(tc))
            .collect();
        let mut clock = 1.0;
        for page in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(5)) {
            let mut projections = Vec::new();
            let mut members: Vec<RemoteMember> = Vec::new();
            for _ in 0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)) {
                clock += 1.0;
                let document = tc.draw(gs::booleans());
                let (table, hosted) = if document {
                    (DOCUMENTS, pool.draw(tc, DOCUMENTS))
                } else {
                    let at = tc.draw(gs::integers::<usize>().max_value(items.len() - 1));
                    ("items", items[at].clone())
                };
                if members
                    .iter()
                    .any(|member| member.server_document_id == hosted)
                {
                    continue;
                }
                let value = if document {
                    let value = json!({ "title": format!("t{clock}") });
                    self.documents.insert(hosted.clone(), value.clone());
                    value
                } else {
                    let mut references = Vec::new();
                    let mut value = json!({ "note": pool.draw(tc, DOCUMENTS) });
                    // A row whose only references sit deep in it is localized all the same.
                    if tc.draw(gs::booleans()) {
                        let reference = pool.draw(tc, DOCUMENTS);
                        references.push(("/ref".to_owned(), DOCUMENTS, reference.clone()));
                        value["ref"] = Value::String(reference);
                    }
                    value["nested"] = nested.value(tc, pool, "/nested", &mut references);
                    self.items.insert(
                        hosted.clone(),
                        Item {
                            value: value.clone(),
                            references,
                        },
                    );
                    value
                };
                projections.push(row(table, &hosted, &value, clock));
                members.push(RemoteMember {
                    table: table.into(),
                    server_document_id: hosted,
                });
            }
            store
                .remote()
                .page()
                .write(RemotePageWrite {
                    subscription: format!("page{page}"),
                    members,
                    projections,
                    merge: Vec::new(),
                    blobs: Vec::new(),
                    received_time: 1,
                    result: None,
                })
                .expect("page write");
        }
    }

    /// Every held item names its references by local id, each of which binds back to the hosted
    /// id it came as; answers the items naming each document, by its hosted id.
    fn items(&self, store: &EmbeddedStore) -> BTreeMap<String, Vec<String>> {
        let mut by_reference: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (hosted, item) in &self.items {
            let id = local(store, "items", hosted);
            let mut held = support::read_doc(store, "items", &id).expect("a delivered row is held");
            assert_eq!(
                held["note"], item.value["note"],
                "a string no validator types as an id is left as it came"
            );
            for (pointer, table, reference) in &item.references {
                let expected = local(store, table, reference);
                assert_eq!(
                    held.pointer(pointer).and_then(Value::as_str),
                    Some(expected.as_str()),
                    "the {table} reference at {pointer} names the device's id for {reference}"
                );
            }
            if let Some(fields) = held.as_object_mut() {
                fields.remove("_id");
                fields.remove("_creationTime");
            }
            let mut bound = storage::json::decode(held).unwrap();
            store.id().hosted().bind("items", &mut bound).expect("bind");
            assert_eq!(
                storage::json::encode(&bound),
                item.value,
                "a pushed after-image names every reference as the deployment sent it"
            );
            if let Some(reference) = item.value["ref"].as_str() {
                by_reference
                    .entry(reference.to_owned())
                    .or_default()
                    .push(id);
            }
        }
        by_reference
    }
}

#[test]
fn a_pulled_row_names_every_reference_by_its_local_id() {
    Hegel::new(|tc: TestCase| {
        let nested = Shape::draw(&tc, 3);
        let path = storage::testkit::Scratch::path("references.db");
        let store = EmbeddedStore::open(path.to_str().expect("path"), "", "").expect("open");
        store.setup(&schema(&nested)).expect("setup");
        let pool = Pool {
            documents: (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(4)))
                .map(|_| Pool::hosted(&tc))
                .collect(),
            files: (0..tc.draw(gs::integers::<usize>().min_value(1).max_value(3)))
                .map(|_| Pool::hosted(&tc))
                .collect(),
        };
        // A file this device uploaded is already mapped to its hosted id before any row names it.
        for (at, hosted) in pool.files.iter().enumerate() {
            if tc.draw(gs::booleans()) {
                store
                    .id()
                    .write(&IdMapping {
                        table: FILES.into(),
                        local_id: format!("{FILES}|{at:032x}"),
                        mapping: IdMappingContent::Mapped {
                            convex_id: hosted.clone(),
                        },
                        created_time: 1,
                        updated_time: 1,
                    })
                    .expect("file mapping");
            }
        }
        let mut delivered = Delivered::default();
        delivered.deliver(&tc, &store, &nested, &pool);
        for (hosted, title) in &delivered.documents {
            let id = local(&store, DOCUMENTS, hosted);
            let held = support::read_doc(&store, DOCUMENTS, &id).expect("a delivered row is held");
            assert_eq!(held["title"], title["title"]);
        }
        let mut by_reference = delivered.items(&store);
        for hosted in &pool.documents {
            let Some(id) = store
                .id()
                .local()
                .read(DOCUMENTS, hosted)
                .expect("mapping read")
            else {
                assert!(
                    !by_reference.contains_key(hosted),
                    "a referenced row has a local id"
                );
                continue;
            };
            let page = store
                .doc()
                .page()
                .read(&ReadSpec {
                    table: "items".into(),
                    index: Some("by_ref".into()),
                    bounds: Some(vec![Bound::Eq {
                        value: ColValue::Text(id),
                    }]),
                    page_size: Some(64),
                    ..ReadSpec::default()
                })
                .expect("index read");
            let mut found = support::doc_ids(&page);
            found.sort();
            let mut expected = by_reference.remove(hosted).unwrap_or_default();
            expected.sort();
            assert_eq!(
                found, expected,
                "an index over a reference finds every row naming {hosted} by its local id"
            );
        }
    })
    .settings(support::settings(150))
    .run();
}
