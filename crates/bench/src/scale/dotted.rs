//! `dotted [dir]`: a deployment's copy of a row, read through `doc().returned`, `doc().read` and a
//! run's `run().read`, on a table whose collaborative field is nested (`a.b`): a held field is
//! rendered into its root field whole and by key (docs/spec/fields/disclosure.yaml, Manifest), a
//! field the device holds no state of is waited for whole and by its root key, and a key of another
//! root never waits on it.

use std::path::Path;

use sequence::Writer;
use storage::{
    EmbeddedStore, Field, FieldAt, MergeFieldDef, MergeFieldKind, RunEffects, RunFinish, RunPush,
    RunRoom, RunRow, RunStart, RunWrite, StorageError, StoreSchema, TableDef, TablePlacement,
    Value,
};
use value::Object;

use crate::fixture::{fresh, minted};

const TABLE: &str = "dots";
const NEEDLE: &str = "needle in a nested field";

fn node<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Object(Object::from(entries))
}

fn typed(kind: &str) -> Value {
    node([("type", Value::String(kind.to_owned()))])
}

fn member(validator: Value) -> Value {
    node([
        ("fieldType", validator),
        ("optional", Value::Boolean(false)),
    ])
}

fn schema() -> StoreSchema {
    let inner = node([
        ("type", Value::String("object".to_owned())),
        ("value", node([("b", member(typed("string")))])),
    ]);
    let document = node([
        ("type", Value::String("object".to_owned())),
        (
            "value",
            node([("a", member(inner)), ("n", member(typed("number")))]),
        ),
    ]);
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: "a.b".to_owned(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                shape: None,
                member: None,
            }],
            document: Some(storage::json::text(&document)),
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

fn insert(store: &EmbeddedStore, id: &str) -> Result<(), StorageError> {
    start(store, "insert")?;
    let mut row = Object::new();
    row.insert("a", Value::Object(Object::new()));
    row.insert("n", Value::Float64(1.0));
    store.run().write(
        &RunWrite::Insert {
            table: TABLE.to_owned(),
            id: id.to_owned(),
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &Value::Object(row).encode(),
    )?;
    store.run().finish(RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn start(store: &EmbeddedStore, mutation: &str) -> Result<(), StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: format!("dots:{mutation}"),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
        }),
    })?;
    Ok(())
}

fn rendered(read: Result<Option<RunRow>, StorageError>) -> bool {
    let Ok(Some(read)) = read else {
        return false;
    };
    let Ok(Value::Object(row)) = Value::decode(&read.row) else {
        return false;
    };
    let inner = match row.get("a") {
        Some(Value::Object(inner)) => inner.get("b"),
        _ => None,
    };
    row.get("a.b").is_none() && inner == Some(&Value::String(NEEDLE.to_owned()))
}

fn run_reads(
    store: &EmbeddedStore,
    id: &str,
    check: &mut dyn FnMut(&str, bool),
) -> Result<(), StorageError> {
    start(store, "reads")?;
    check(
        "held, a mutation's read of an untouched row",
        rendered(store.run().read(TABLE, id, true)),
    );
    check(
        "held, a nested query's read of an untouched row",
        rendered(store.run().read(TABLE, id, false)),
    );
    let mut patch = Object::new();
    patch.insert("n", Value::Float64(2.0));
    store.run().write(
        &RunWrite::Patch {
            table: TABLE.to_owned(),
            id: id.to_owned(),
            unset: Vec::new(),
            time: None,
            root: true,
        },
        RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        },
        &Value::Object(patch).encode(),
    )?;
    check(
        "held, a mutation's read of a patched row",
        rendered(store.run().read(TABLE, id, true)),
    );
    store.run().finish(RunFinish::Threw)?;
    Ok(())
}

fn holds(page: &storage::Page, needle: &str) -> bool {
    page.rows.pieces().iter().any(|piece| {
        piece
            .windows(needle.len())
            .any(|at| at == needle.as_bytes())
    })
}

fn pending<T>(read: &Result<T, StorageError>) -> bool {
    matches!(read, Err(StorageError::FieldPending(_)))
}

pub(super) fn run(dir: &Path) -> Result<bool, StorageError> {
    let path = fresh(dir, "scale-dotted");
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store.migration().prepare(&schema())?;
    let writer = Writer::replica(&value::Hex::encode(&store.replica().id()?));
    store.fields().bind(writer)?;
    let (held, bare) = (minted(TABLE, 1), minted(TABLE, 2));
    insert(&store, &held)?;
    insert(&store, &bare)?;
    let field = Field::new(
        FieldAt::new(TABLE, &held, "a.b"),
        b"dots-row-a-b",
        &sequence::Kind::Text,
    );
    store.fields().hold(&field, 0, Some([1; 16]))?;
    let counter = store.fields().replica()?.next;
    store.fields().author(
        counter,
        &format!("m:{counter}"),
        &[(field, Value::String(NEEDLE.to_owned()))],
    )?;

    let doc = store.doc();
    let ids = |id: &String| vec![id.clone()];
    let key = |name: &str| vec![name.to_owned()];
    let mut failures = 0_u64;
    let mut check = |what: &str, ok: bool| {
        println!("dotted {what}: {}", if ok { "ok" } else { "WRONG" });
        failures += u64::from(!ok);
    };

    let read = doc.read(TABLE, &ids(&held), None, false);
    check(
        "held, read whole",
        read.as_ref().is_ok_and(|read| holds(&read.page, NEEDLE)),
    );
    let returned = doc.returned(TABLE, &ids(&held), &[]);
    check(
        "held, returned whole",
        returned
            .as_ref()
            .is_ok_and(|read| holds(&read.page, NEEDLE)),
    );
    let returned = doc.returned(TABLE, &ids(&held), &key("a"));
    check(
        "held, returned by its root key",
        returned
            .as_ref()
            .is_ok_and(|read| holds(&read.page, NEEDLE)),
    );
    let returned = doc.returned(TABLE, &ids(&held), &key("n"));
    check(
        "held, returned by another key",
        returned
            .as_ref()
            .is_ok_and(|read| !holds(&read.page, NEEDLE)),
    );
    check(
        "unheld, returned whole waits",
        pending(&doc.returned(TABLE, &ids(&bare), &[])),
    );
    check(
        "unheld, returned by its root key waits",
        pending(&doc.returned(TABLE, &ids(&bare), &key("a"))),
    );
    check(
        "unheld, returned by another key does not wait",
        doc.returned(TABLE, &ids(&bare), &key("n")).is_ok(),
    );
    run_reads(&store, &held, &mut check)?;

    println!(
        "{}",
        super::gate(
            "Manifest",
            "reads of a nested collaborative field answered wrongly",
            "reads",
            (10, 10),
            (failures, failures),
            "= 0",
            failures == 0,
        )
    );
    Ok(failures == 0)
}
