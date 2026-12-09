//! `bench-store twin declared`: a write takes a declared argument as its whole value only when it
//! writes that argument's value (docs/spec/fields/base.yaml, Declared), hand built where the drawn
//! histories cannot reach it: their calls declare no collaborative argument. A call declaring one,
//! a rich `content`, writes it to the row's rich `body` beside a value it made for the row's held
//! object `card`, as the notes demo's `blocks:edit` writes `content` beside `children`. The
//! queued push must name `content` for `body` alone: the deployment hands a held field's head to
//! the argument its record names (`Replays.handed`), so naming it for `card` hands the call
//! `content: card`, which its validator refuses and its device keeps as a rejected revision.

use std::path::Path;
use std::sync::Arc;

use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, MergeFieldDef, MergeFieldKind, RemoteMember,
    RemotePageWrite, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StoreSchema,
    TableDef, TablePlacement,
};
use value::{Object, Value};

use super::Out;
use super::deployment::held;

const NOTES: &str = "notes";
const BODY: &str = "body";
const CARD: &str = "card";
const CONTENT: &str = "content";

fn field(name: &str, kind: MergeFieldKind) -> MergeFieldDef {
    MergeFieldDef {
        field: name.to_owned(),
        kind,
        optional: true,
        validator: None,
        shape: None,
        member: None,
    }
}

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: NOTES.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![
                field(BODY, MergeFieldKind::Rich),
                field(CARD, MergeFieldKind::Object),
            ],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

fn rich(text: &str) -> Value {
    Value::Object(Object::from([
        ("text".to_owned(), Value::String(text.to_owned())),
        ("marks".to_owned(), Value::Array(Vec::new())),
    ]))
}

/// The row as a page lands it, so the call's write is a patch of a row the store holds.
fn landed(store: &EmbeddedStore, id: &str) -> Out<()> {
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert(BODY, rich(""));
    row.insert(CARD, Value::Object(Object::new()));
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "s".to_owned(),
            members: Membership::Whole(vec![RemoteMember {
                table: NOTES.to_owned(),
                server_document_id: id.to_owned(),
            }]),
            projections: vec![AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: id.to_owned(),
                plain_hash: "0".repeat(64),
                row: Some(value::Shared::from(&Value::Object(row))),
                logical_clock: Some(1),
                received_time: 1,
            }],
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(held)?;
    Ok(())
}

/// The call `{ content }` writing `content` to `body` and `{ stamp: 1 }` to `card`: the argument
/// the queued push names for each field the call wrote, by field. The page hands `body` no
/// capability, so its field log may queue no row (docs/spec/fields/log.yaml, Unlanded).
fn named(dir: &Path) -> Out<Vec<(String, Option<String>)>> {
    let db = dir.join("declared.db").to_string_lossy().into_owned();
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store =
        EmbeddedStore::open(&db, "", "identity", [0; 32], bench_trace::KEY, now).map_err(held)?;
    store.migration().prepare(&schema()).map_err(held)?;
    let id = bench_trace::fixture::minted(NOTES, 0);
    landed(&store, &id)?;
    let content = rich("a");
    store
        .run()
        .start(RunStart {
            device: false,
            args: Some(Value::Object(Object::from([(
                CONTENT.to_owned(),
                content.clone(),
            )]))),
            call: None,
            push: Some(RunPush {
                mutation_id: "declared".to_owned(),
                function: "notes:edit".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: vec![(CONTENT.to_owned(), "rich".to_owned())],
            }),
        })
        .map_err(held)?;
    let patch = Object::from([
        (BODY.to_owned(), content),
        (
            CARD.to_owned(),
            Value::Object(Object::from([("stamp".to_owned(), Value::Float64(1.0))])),
        ),
    ]);
    store
        .run()
        .write(
            &RunWrite::Patch {
                table: NOTES.to_owned(),
                id,
                unset: Vec::new(),
                time: None,
                root: true,
            },
            RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &Value::Object(patch).encode(),
        )
        .map_err(held)?;
    store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })
        .map_err(held)?;
    let push = store
        .remote()
        .envelope()
        .after(None)
        .map_err(held)?
        .ok_or("the call queued no push")?
        .push;
    Ok(push
        .fields
        .into_iter()
        .map(|row| (row.field, row.argument))
        .chain(push.held.into_iter().map(|row| (row.name, row.argument)))
        .collect())
}

pub(super) fn declared() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-declared-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        println!("declared: threw {error}");
        return false;
    }
    let ran = named(&dir);
    std::fs::remove_dir_all(&dir).ok();
    let named = match ran {
        Ok(named) => named,
        Err(error) => {
            println!("declared: threw {error}");
            return false;
        }
    };
    let of = |name: &str| {
        named
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, argument)| argument.as_deref())
    };
    let (body, card) = (of(BODY), of(CARD));
    let exact = matches!(body, None | Some(Some(CONTENT))) && card == Some(None);
    let shown = |argument: Option<Option<&str>>| match argument {
        None => "no row".to_owned(),
        Some(None) => "no argument".to_owned(),
        Some(Some(argument)) => format!("`{argument}`"),
    };
    println!(
        "declared: {}: body names {}, card names {} (expected `{CONTENT}` or no row, and no argument)",
        if exact { "ok" } else { "RED" },
        shown(body),
        shown(card)
    );
    exact
}
