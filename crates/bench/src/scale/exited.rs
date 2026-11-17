//! `exited`, run by `fielded <dir>` (docs/spec/fields/sequencer.yaml, Lag): a page write dropping
//! `m` members whose two fields are owed and followed, at `10m` and `10x` pages, past no fields.
//! The fields are rich: a held text field is followed by no field log.

use std::path::Path;
use std::sync::Arc;

use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, MergeFieldDef, MergeFieldKind, RemoteMember,
    RemotePageWrite, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, StoreSchema,
    TableDef, TablePlacement, Value,
};
use value::Object;

use super::fielded::{Failed, failed};
use super::store::convex_id;

const FIELDED: &str = "fielded";
const PLAIN: &str = "plain";
const FIELDS: [&str; 2] = ["body", "title"];

fn schema() -> StoreSchema {
    let table = |name: &str, merge_fields| {
        Arc::new(TableDef {
            name: name.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields,
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })
    };
    let fields = FIELDS
        .iter()
        .map(|field| MergeFieldDef {
            field: (*field).to_owned(),
            kind: MergeFieldKind::Rich,
            optional: true,
            validator: None,
            shape: None,
            member: None,
        })
        .collect();
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![table(FIELDED, fields), table(PLAIN, Vec::new())],
    }
}

fn page(table: &str, subscription: &str, ids: &[String]) -> RemotePageWrite {
    RemotePageWrite {
        withheld: Vec::new(),
        subscription: subscription.to_owned(),
        members: Membership::Whole(
            ids.iter()
                .map(|id| RemoteMember {
                    table: table.to_owned(),
                    server_document_id: id.clone(),
                })
                .collect(),
        ),
        projections: ids
            .iter()
            .map(|id| {
                let mut row = Object::new();
                row.insert("_id", Value::String(id.clone()));
                row.insert("_creationTime", Value::Float64(1.0));
                AuthoritativeRow {
                    table: table.to_owned(),
                    local_document_id: None,
                    server_document_id: id.clone(),
                    plain_hash: "0".repeat(64),
                    row: Some(Value::Object(row)),
                    logical_clock: Some(1),
                    received_time: 1,
                }
            })
            .collect(),
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    }
}

fn written(store: &EmbeddedStore, table: &str, ids: &[String]) -> Result<(), Failed> {
    for (at, chunk) in ids.chunks(64).enumerate() {
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: format!("w{at}"),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })?;
        for id in chunk {
            let mut patch = Object::new();
            for field in FIELDS {
                patch.insert(
                    field,
                    Value::Object(Object::from([
                        ("text".to_owned(), Value::String("x".to_owned())),
                        ("marks".to_owned(), Value::Array(Vec::new())),
                    ])),
                );
            }
            store.run().write(
                &RunWrite::Patch {
                    table: table.to_owned(),
                    id: id.clone(),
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
        }
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
    }
    Ok(())
}

struct Dropped {
    operations: u64,
    followed: u64,
    landed: u64,
}

fn dropped(dir: &Path, table: &str, members: usize, pages: usize) -> Result<Dropped, Failed> {
    let (store, _) =
        super::driver::store(dir, &format!("exited-{table}-{members}-{pages}")).map_err(failed)?;
    store.migration().prepare(&schema())?;
    let ids: Vec<String> = (0..members).map(convex_id).collect();
    store.remote().page().write(page(table, "dropped", &ids))?;
    for at in 0..pages {
        let id = convex_id(members + at);
        store
            .remote()
            .page()
            .write(page(table, &format!("s{at}"), &[id]))?;
    }
    written(&store, table, &ids)?;
    if table == FIELDED {
        let grants: Vec<_> = ids
            .iter()
            .flat_map(|id| {
                FIELDS.iter().map(move |field| {
                    (
                        FIELDED.to_owned(),
                        id.clone(),
                        (*field).to_owned(),
                        "cap".to_owned(),
                        1,
                    )
                })
            })
            .collect();
        store.fields().grant_all(&grants)?;
    }
    store.fields().ended()?;
    let before = store.maintenance().counters().operations;
    store.remote().page().write(page(table, "dropped", &[]))?;
    let operations = store.maintenance().counters().operations - before;
    let follows: Vec<_> = store
        .fields()
        .followed()?
        .into_iter()
        .filter(|follow| follow.table == table)
        .collect();
    let before = store.maintenance().counters().operations;
    for follow in &follows {
        let place = (
            follow.table.clone(),
            follow.row.clone(),
            follow.field.clone(),
        );
        store.fields().owed(&place)?;
        store.fields().disclosers(&follow.table, &follow.row)?;
    }
    let landed = store.maintenance().counters().operations - before;
    Ok(Dropped {
        operations,
        followed: follows.len() as u64,
        landed,
    })
}

struct Exit {
    past: u64,
    followed: u64,
    landed: u64,
}

fn exited(dir: &Path, members: usize, pages: usize) -> Result<Exit, Failed> {
    let fielded = dropped(dir, FIELDED, members, pages)?;
    let plain = dropped(dir, PLAIN, members, pages)?;
    println!(
        "exited: {members} members, {pages} pages: write {} operations, plain {}; followed {}, \
         land {} operations",
        fielded.operations, plain.operations, fielded.followed, fielded.landed
    );
    Ok(Exit {
        past: fielded.operations.saturating_sub(plain.operations),
        followed: fielded.followed,
        landed: fielded.landed,
    })
}

pub(super) fn run(dir: &Path) -> Result<bool, Failed> {
    let (members, pages) = (100, 20);
    let small = exited(dir, members, pages)?;
    let large = exited(dir, 10 * members, pages)?;
    let crowded = exited(dir, members, 10 * pages)?;
    let fields = FIELDS.len() as u64;
    let named = |exit: &Exit, members: usize| {
        let want = members as u64 * fields;
        exit.followed == want
    };
    let all = named(&small, members) && named(&large, 10 * members) && named(&crowded, members);
    let n = members as u64;
    println!(
        "{}",
        super::gate(
            15,
            "exited: fields followed",
            "fields",
            (n, 10 * n),
            (small.followed, large.followed),
            "= members x fields",
            all,
        )
    );
    let mut held = all;
    held &= super::linear(
        15,
        "exited: dropped members",
        "store operations past no fields",
        n,
        small.past,
        large.past,
    );
    let each = |exit: &Exit| exit.landed / exit.followed.max(1);
    held &= super::flat(
        15,
        "exited: land per followed field",
        "store operations a field",
        n,
        each(&small),
        each(&large),
    );
    held &= super::flat(
        15,
        "exited: dropped members, by pages",
        "store operations past no fields",
        pages as u64,
        small.past,
        crowded.past,
    );
    held &= super::flat(
        15,
        "exited: land per followed field, by pages",
        "store operations a field",
        pages as u64,
        each(&small),
        each(&crowded),
    );
    Ok(held)
}
