//! `scale late`: a row that lands after the rows naming it, over the store alone, where the order is
//! exact (docs/spec/storage/ids.md, Unnamed, Queued). [`HOLDERS`] memos land naming a vault by its
//! hosted id, as the deployment's own code writes them. A queued call deletes the third and is
//! refused, which writes it back; the first two are then edited, and the vault lands while both
//! edits are pending. One edit is refused, which writes its memo's kept copy back; the other stays
//! pending. An index asked by the vault's `_id` finds every one, as Convex answers it, and so it does
//! where the vault is this device's own insert, edited again, and its answer says the deployment has
//! deleted it since. So it does once a pair alone files the vault's hosted id, and once an emptied
//! store restores that pair after the memos landed, and once a delete of the vault, pending as they
//! landed, is refused. A page of memos
//! decodes each one's vault once, to name it by the id the store files it under and to note the vault
//! that has not landed (docs/spec/principles.yaml, Cost).

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;

use bench_trace::fixture::numbered_id;
use storage::{
    AuthoritativeRow, Bound, ColValue, ColumnDef, EmbeddedStore, IndexDef, Membership, Plan,
    Rejection, RemoteIdMap, RemotePageWrite, RemoteRowTarget, RemoteSettlementOutcome, RunEffects,
    RunFinish, RunPush, RunRoom, RunStart, RunWrite, StorageError, StoreSchema, TableDef,
    TablePlacement,
};
use value::{Object, Value};

use super::store::notes::{open_with, settle};
use crate::fixture::{fresh, minted};

const VAULTS: &str = "vaults";
const MEMOS: &str = "memos";
const HOLDERS: usize = 10;
const VAULT: usize = 5_000;
/// The rows of the page counted, and ten times them.
const ROWS: [usize; 2] = [200, 2_000];

/// The hosted id of the row `at` of `table`, each table under a number of its own.
fn hosted(table: &str, at: usize) -> String {
    numbered_id(if table == VAULTS { 10_002 } else { 10_001 }, at)
}

fn table(name: &str, document: Option<&str>, indexed: &[&str]) -> std::sync::Arc<TableDef> {
    std::sync::Arc::new(TableDef {
        name: name.to_owned(),
        placement: TablePlacement::Replicated,
        columns: (indexed.iter())
            .map(|field| ColumnDef {
                name: (*field).to_owned(),
                field: Some((*field).to_owned()),
            })
            .collect(),
        merge_fields: Vec::new(),
        document: document.map(str::to_owned),
        indexes: (indexed.iter())
            .map(|field| IndexDef {
                name: format!("by_{field}"),
                fields: vec![(*field).to_owned()],
                columns: None,
            })
            .collect(),
        search_indexes: Vec::new(),
        vector_indexes: Vec::new(),
        staged_vectors: Vec::new(),
        scope: None,
    })
}

fn schema() -> StoreSchema {
    let memo = r#"{"type":"object","value":{"text":{"fieldType":{"type":"string"},"optional":false},"vault":{"fieldType":{"type":"id","tableName":"vaults"},"optional":false}}}"#;
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            table(MEMOS, Some(memo), &["vault"]),
            table(VAULTS, None, &[]),
        ],
    }
}

fn authored(table: &str, at: usize, fields: &[(&str, String)]) -> AuthoritativeRow {
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    for (field, value) in fields {
        row.insert(*field, Value::String(value.clone()));
    }
    AuthoritativeRow {
        pairs: storage::Packed::default(),
        table: table.to_owned(),
        local_document_id: Some(minted(table, at)),
        server_document_id: hosted(table, at),
        plain_hash: format!("h{at}"),
        row: Some(value::Shared::from(&Value::Object(row))),
        logical_clock: Some(1),
        received_time: 1,
    }
}

pub(super) fn page(store: &EmbeddedStore, rows: Vec<AuthoritativeRow>) -> Result<(), StorageError> {
    let members = (rows.iter())
        .map(|row| {
            let (table, id) = (row.table.clone(), row.server_document_id.clone());
            (table, id, row.plain_hash.clone())
        })
        .collect::<Vec<_>>();
    let members = Membership::whole(
        (members.iter()).map(|(table, id, print)| (table.as_str(), id.as_str(), print.as_str())),
    );
    store.remote().page().write(RemotePageWrite {
        subscription: format!("page:{}", rows.first().map_or("", |row| &row.table)),
        members,
        projections: rows,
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
        carried: Vec::new(),
    })?;
    Ok(())
}

/// A queued call making one write, whose commit this answers.
fn called(store: &EmbeddedStore, call: &str, write: &RunWrite) -> Result<i64, StorageError> {
    store.run().start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: call.to_owned(),
            function: "memos:write".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let room = RunRoom {
        read: usize::MAX,
        written: usize::MAX,
        audience: None,
    };
    let mut fields = Object::new();
    fields.insert("text", Value::String("edited".to_owned()));
    (store.run()).write(write, room, &Value::Object(fields).encode())?;
    Ok(store
        .run()
        .finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?
        .commit_seq)
}

/// The memo `at` edited by a queued call, whose commit this answers.
fn edited(store: &EmbeddedStore, at: usize) -> Result<i64, StorageError> {
    let patch = RunWrite::Patch {
        table: MEMOS.to_owned(),
        id: minted(MEMOS, at),
        unset: Vec::new(),
        root: true,
    };
    called(store, &format!("edit{at}"), &patch)
}

/// The queued call `call`, which wrote the row `at` of `table`, refused.
fn refused(
    store: &EmbeddedStore,
    call: &str,
    commit: i64,
    (table, at): (&'static str, usize),
) -> Result<(), StorageError> {
    let outcome = RemoteSettlementOutcome::Rejected {
        rejection: Rejection::Rejected,
        schedules: Vec::new(),
        targets: vec![RemoteRowTarget {
            table,
            local_document_id: minted(table, at).into(),
            retain: false,
        }],
        projections: Vec::new(),
    };
    settle(store, call, commit, outcome)
}

/// The memo `at` as it lands, naming the vault by its hosted id.
fn memo(at: usize) -> AuthoritativeRow {
    let fields = [
        ("text", "landed".to_owned()),
        ("vault", hosted(VAULTS, VAULT)),
    ];
    authored(MEMOS, at, &fields)
}

/// The memos an index asked by the vault's `_id` does not find.
fn unfound(store: &EmbeddedStore) -> Result<usize, StorageError> {
    let plan = Plan {
        table: MEMOS.to_owned(),
        index: Some("by_vault".to_owned()),
        bounds: Some(vec![Bound::Eq {
            value: ColValue::Text(minted(VAULTS, VAULT)),
        }]),
        take: usize::MAX,
        ..Plan::default()
    };
    (store.doc().plan().read(&plan)).map(|answer| HOLDERS.saturating_sub(answer.read))
}

/// The memos missed before the refusal and after it.
fn missed(dir: &Path) -> Result<[usize; 2], StorageError> {
    let store = open_with(dir, "scale-late", &schema())?;
    page(&store, (0..HOLDERS).map(memo).collect())?;
    let delete = RunWrite::Delete {
        table: MEMOS.to_owned(),
        id: minted(MEMOS, 2),
        root: true,
    };
    let deleted = called(&store, "delete2", &delete)?;
    refused(&store, "delete2", deleted, (MEMOS, 2))?;
    let first = edited(&store, 0)?;
    edited(&store, 1)?;
    page(&store, vec![authored(VAULTS, VAULT, &[])])?;
    let pending = unfound(&store)?;
    refused(&store, "edit0", first, (MEMOS, 0))?;
    let after = unfound(&store)?;
    store.close()?;
    Ok([pending, after])
}

/// The memos missed once this device's delete of the vault is refused, the memos landed while it was
/// pending.
fn revived(dir: &Path) -> Result<usize, StorageError> {
    let store = open_with(dir, "scale-late-revived", &schema())?;
    page(&store, vec![authored(VAULTS, VAULT, &[])])?;
    let delete = RunWrite::Delete {
        table: VAULTS.to_owned(),
        id: minted(VAULTS, VAULT),
        root: true,
    };
    let deleted = called(&store, "delete", &delete)?;
    page(&store, (0..HOLDERS).map(memo).collect())?;
    refused(&store, "delete", deleted, (VAULTS, VAULT))?;
    let missed = unfound(&store)?;
    store.close()?;
    Ok(missed)
}

/// What the answer to the vault's own insert carries of it.
#[derive(Clone, Copy)]
enum Answered {
    Nothing,
    Row,
    Deleted,
}

/// The memos missed once the vault's own insert settles as `answered`, an edit of the vault `edited`
/// after it still pending, and once a page then lands the vault.
fn settled(dir: &Path, edited: bool, answered: Answered) -> Result<[usize; 2], StorageError> {
    let name = format!("scale-late-settled-{edited}-{}", answered as u8);
    let store = open_with(dir, &name, &schema())?;
    let (table, id) = (VAULTS.to_owned(), minted(VAULTS, VAULT));
    let insert = RunWrite::Insert {
        table: table.clone(),
        id: id.clone(),
        root: true,
    };
    let inserted = called(&store, "insert", &insert)?;
    if edited {
        let patch = RunWrite::Patch {
            table: table.clone(),
            id: id.clone(),
            unset: Vec::new(),
            root: true,
        };
        called(&store, "edit", &patch)?;
    }
    page(&store, (0..HOLDERS).map(memo).collect())?;
    let row = AuthoritativeRow {
        logical_clock: Some(2),
        ..authored(VAULTS, VAULT, &[("text", "edited".to_owned())])
    };
    let projections = match answered {
        Answered::Nothing => Vec::new(),
        Answered::Row => vec![row],
        Answered::Deleted => vec![AuthoritativeRow { row: None, ..row }],
    };
    let outcome = RemoteSettlementOutcome::Applied {
        ids: vec![RemoteIdMap {
            table,
            server_document_id: hosted(VAULTS, VAULT),
            local_document_id: id,
        }],
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections,
        revisions: std::sync::Arc::from(Vec::new()),
        committed_at: Some(2),
    };
    settle(&store, "insert", inserted, outcome)?;
    let settled = unfound(&store)?;
    if !matches!(answered, Answered::Deleted) {
        let row = AuthoritativeRow {
            logical_clock: Some(3),
            ..authored(VAULTS, VAULT, &[("text", "edited".to_owned())])
        };
        page(&store, vec![row])?;
    }
    let landed = unfound(&store)?;
    store.close()?;
    Ok([settled, landed])
}

/// The memos missed once a pair alone files the hosted id of the vault, this device's own insert
/// still pending, and once the memos land beside the vault's page, between two vaults of it.
fn paired(dir: &Path) -> Result<[usize; 2], StorageError> {
    let store = open_with(dir, "scale-late-paired", &schema())?;
    let insert = RunWrite::Insert {
        table: VAULTS.to_owned(),
        id: minted(VAULTS, VAULT),
        root: true,
    };
    called(&store, "insert", &insert)?;
    page(&store, (0..HOLDERS).map(memo).collect())?;
    store.id().name(&[RemoteIdMap {
        table: VAULTS.to_owned(),
        server_document_id: hosted(VAULTS, VAULT),
        local_document_id: minted(VAULTS, VAULT),
    }])?;
    let paired = unfound(&store)?;
    store.close()?;
    let store = open_with(dir, "scale-late-beside", &schema())?;
    let mut rows = vec![authored(VAULTS, VAULT + 1, &[])];
    rows.extend((0..HOLDERS).map(memo));
    rows.push(authored(VAULTS, VAULT, &[]));
    page(&store, rows)?;
    let beside = unfound(&store)?;
    store.close()?;
    Ok([paired, beside])
}

/// The memos missed once an emptied store restores the pair of the vault, this device's own insert
/// settled before the emptying, the memos landed since (docs/spec/storage/ids.md, Reset).
fn restored(dir: &Path) -> Result<usize, StorageError> {
    let path = fresh(dir, "scale-late-restored");
    let inputs = crate::fixture::inputs::Inputs::open(&path)?;
    let open = |emptied: bool| {
        let (opened, entropy) = if emptied {
            let opened: fn(_, _, _, _, _, _) -> _ = EmbeddedStore::open_emptied;
            (opened, inputs.emptied())
        } else {
            let opened: fn(_, _, _, _, _, _) -> _ = EmbeddedStore::open;
            (opened, inputs.entropy)
        };
        let store = opened(
            path.as_str(),
            "selector",
            "identity",
            entropy,
            crate::KEY,
            inputs.now,
        )?;
        store.migration().prepare(&schema())?;
        Ok::<_, StorageError>(store)
    };
    let store = open(false)?;
    let (table, id) = (VAULTS.to_owned(), minted(VAULTS, VAULT));
    let insert = RunWrite::Insert {
        table: table.clone(),
        id: id.clone(),
        root: true,
    };
    let inserted = called(&store, "insert", &insert)?;
    let outcome = RemoteSettlementOutcome::Applied {
        ids: vec![RemoteIdMap {
            table,
            server_document_id: hosted(VAULTS, VAULT),
            local_document_id: id,
        }],
        dropped: Vec::new(),
        schedules: Vec::new(),
        projections: Vec::new(),
        revisions: std::sync::Arc::from(Vec::new()),
        committed_at: Some(2),
    };
    settle(&store, "insert", inserted, outcome)?;
    store.outbox().keep()?;
    store.close()?;
    drop(store);
    let store = open(true)?;
    page(&store, (0..HOLDERS).map(memo).collect())?;
    if store
        .id()
        .mapping(
            VAULTS,
            value::RowId::decode(&minted(VAULTS, VAULT))
                .ok_or_else(|| StorageError::Invariant("a minted id reads as none".to_owned()))?,
        )?
        .is_some()
    {
        return Err(StorageError::Invariant(
            "the emptied store holds the pair before its restore".to_owned(),
        ));
    }
    store.outbox().restore_all()?;
    let missed = unfound(&store)?;
    store.close()?;
    Ok(missed)
}

/// The `v.id` fields a landing page of `rows` memos decodes, each naming a vault that `landed` before.
fn decoded(dir: &Path, rows: usize, landed: bool) -> Result<u64, StorageError> {
    let store = open_with(dir, "scale-late-walked", &schema())?;
    if landed {
        page(&store, vec![authored(VAULTS, VAULT, &[])])?;
    }
    let memos = (0..rows).map(memo).collect();
    let before = storage::REBOUND.load(Ordering::Relaxed);
    page(&store, memos)?;
    let decoded = storage::REBOUND.load(Ordering::Relaxed) - before;
    store.close()?;
    Ok(decoded)
}

/// Whether a page decodes each memo's vault once, at [`ROWS`].
fn walked(dir: &Path) -> Result<bool, StorageError> {
    let mut pass = true;
    for (landed, vault) in [(true, "a vault that landed"), (false, "one that has not")] {
        let [at, at_m] = [
            decoded(dir, ROWS[0], landed)?,
            decoded(dir, ROWS[1], landed)?,
        ];
        let sizes = (ROWS[0] as u64, ROWS[1] as u64);
        let once = (at, at_m) == sizes;
        pass &= once;
        println!(
            "{}",
            super::gate(
                "",
                &format!("id fields a page decodes landing rows that each name {vault}"),
                "fields",
                sizes,
                (at, at_m),
                "= 1 a row",
                once
            )
        );
    }
    Ok(pass)
}

/// The memos missed at each point the row they name is filed by.
fn misses(dir: &Path) -> Result<Vec<(&'static str, usize)>, StorageError> {
    let [pending, after] = missed(dir)?;
    let mut missed = vec![
        (
            "once it lands, one of them deleted by a refused call and two edited and pending",
            pending,
        ),
        ("once one of those edits is refused", after),
    ];
    let [paired, beside] = paired(dir)?;
    missed.extend([
        ("once a pair alone files its hosted id", paired),
        ("once one page lands another vault, them and it", beside),
        ("once an emptied store restores its pair", restored(dir)?),
        (
            "once a delete of it is refused, them landed while it was pending",
            revived(dir)?,
        ),
    ]);
    for (when, edited, answered) in [
        (
            "once its own insert settles, the answer carrying nothing of it, or once a page then lands it",
            false,
            Answered::Nothing,
        ),
        (
            "once its own insert settles, the answer carrying it, or once a page then lands it",
            false,
            Answered::Row,
        ),
        (
            "once its own insert settles, the answer carrying nothing of it and an edit pending, or once a page then lands it",
            true,
            Answered::Nothing,
        ),
        (
            "once its own insert settles, the answer carrying it and an edit pending, or once a page then lands it",
            true,
            Answered::Row,
        ),
        (
            "once its own insert settles, the answer saying it is deleted and an edit pending",
            true,
            Answered::Deleted,
        ),
    ] {
        let [settled, landed] = settled(dir, edited, answered)?;
        missed.push((when, settled.max(landed)));
    }
    Ok(missed)
}

pub fn run(dir: &Path) -> ExitCode {
    let missed = match misses(dir) {
        Ok(missed) => missed,
        Err(error) => {
            eprintln!("late: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut pass = true;
    for (when, missed) in missed {
        pass &= missed == 0;
        println!(
            "{}",
            super::gate(
                "",
                &format!("rows landed before the row they name that an index on it misses, {when}"),
                "rows",
                (HOLDERS as u64, HOLDERS as u64),
                (missed, missed),
                "= 0",
                missed == 0
            )
        );
    }
    match walked(dir) {
        Ok(once) => pass &= once,
        Err(error) => {
            eprintln!("late: {error}");
            return ExitCode::FAILURE;
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
