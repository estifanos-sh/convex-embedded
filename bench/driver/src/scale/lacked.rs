//! docs/spec/fields/log.yaml, Unlanded: a blind `patch` of a field the row lacks, and a let-go
//! under a grant older than the one a page handed since.

#![expect(
    clippy::use_debug,
    reason = "a harness: its failures name what they saw"
)]

use std::path::Path;

use sequence::fold::{Fold, Row};
use sequence::{Kind, Writer};
use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, PageRow, RemoteMember, RemotePageWrite,
    RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, Value,
};
use value::Object;

use super::fold::{BODY, DOC, Device, NOTE, NOTES, PAGES, stamped, unlanded_device};

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

/// A write of `text` into `row`'s logged body as an application writes it back
/// ([`super::fold::edited`]).
pub fn logged(store: &EmbeddedStore, id: &str, row: &str, text: &str) -> Result<(), String> {
    let image = store
        .doc()
        .image(NOTES, row)
        .map_err(|error| error.to_string())?;
    let read = image.as_ref().and_then(|image| image.get(BODY));
    patch(store, id, row, BODY, &super::fold::edited(read, text))
}

pub fn plain(store: &EmbeddedStore, id: &str, row: &str) -> Result<(), String> {
    patch(store, id, row, "title", &Value::Float64(1.0))
}

fn patch(
    store: &EmbeddedStore,
    id: &str,
    row: &str,
    field: &str,
    written: &Value,
) -> Result<(), String> {
    let run = || {
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: id.to_owned(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })?;
        store.run().write(
            &RunWrite::Patch {
                table: NOTES.to_owned(),
                id: row.to_owned(),
                unset: Vec::new(),
                time: None,
                root: true,
            },
            ROOM,
            &Value::Object(Object::from([(field.to_owned(), written.clone())])).encode(),
        )?;
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
        Ok::<_, storage::StorageError>(())
    };
    run().map_err(|error| error.to_string())
}

fn seed(kind: Kind, written: &Value) -> Result<Row, String> {
    let writer = Writer::deployment();
    let mut log = Fold::new(kind, Fold::TOP);
    let frontier = log.frontier();
    let ops = log
        .write(None, (&writer, 1), (&writer, 1), written)
        .map_err(|error| error.to_string())?;
    Ok(Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    })
}

fn page(device: &Device, body: Option<Value>, grant: Option<(&str, i64)>) -> Result<(), String> {
    let (table, id, field) = device.place();
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    if let Some(body) = body {
        row.insert(field.as_str(), body);
    }
    let member = RemoteMember {
        table: table.clone(),
        server_document_id: id.clone(),
    };
    device
        .store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "s".to_owned(),
            members: Membership::Whole(vec![member.clone()]),
            projections: vec![AuthoritativeRow {
                table,
                local_document_id: None,
                server_document_id: id,
                plain_hash: "2".repeat(64),
                row: Some(value::Shared::from(&Value::Object(row))),
                logical_clock: Some(3),
                received_time: 3,
            }],
            holdings: vec![PageRow {
                member,
                files: Vec::new(),
                grants: grant
                    .map(|(cap, up_to)| (field.clone(), cap.to_owned(), up_to))
                    .into_iter()
                    .collect(),
            }],
            files: Vec::new(),
            received_time: 3,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn blind(dir: &Path) -> Result<(bool, usize, Value, Option<String>), String> {
    let error = |error: storage::StorageError| error.to_string();
    let mut device = Device::open_on(dir, "lacked-blind", PAGES, DOC).map_err(error)?;
    page(&device, None, Some(("cap", 5)))?;
    device
        .put(Object::from([(
            DOC.to_owned(),
            Value::String("x".to_owned()),
        )]))
        .map_err(error)?;
    let queued = device
        .store
        .remote()
        .envelope()
        .after(None)
        .map_err(error)?
        .ok_or("no record is queued")?;
    let waited = device.store.fields().landing(&queued.push).map_err(error)?;
    let log = seed(Kind::Text, &Value::String("hello".to_owned()))?;
    device.fed_under(vec![&log], 5).map_err(error)?;
    let (rows, _) = device.queued_rows().map_err(error)?;
    let deployed = if rows.is_empty() {
        Value::String("x".to_owned())
    } else {
        let mut model = Fold::new(Kind::Text, Fold::TOP);
        model.apply(&log).map_err(|error| error.to_string())?;
        for row in &rows {
            model
                .apply(&stamped(row, 2))
                .map_err(|error| error.to_string())?;
        }
        model.value(None).map_err(|error| error.to_string())?
    };
    Ok((waited, rows.len(), deployed, device.body().map_err(error)?))
}

fn newer(dir: &Path) -> Result<(Option<i64>, bool), String> {
    let error = |error: storage::StorageError| error.to_string();
    let mut device = unlanded_device(dir, "lacked-newer", "base").map_err(error)?;
    let note = |text: &str| Object::from([(NOTE.to_owned(), super::fold::logged(text))]);
    let sent = device.put(note("basex")).map_err(error)?;
    page(
        &device,
        Some(super::fold::logged("basex")),
        Some(("newer", 9)),
    )?;
    let other = seed(super::fold::logged_kind(), &super::fold::logged("other"))?;
    device.fed_under(vec![&other], 5).map_err(error)?;
    device.merged(&sent).map_err(error)?;
    let (table, row, field) = device.place();
    let bound = device
        .store
        .fields()
        .grant(&table, &row, &field)
        .map_err(error)?
        .map(|(_, up_to)| up_to);
    device.put(note("basexy")).map_err(error)?;
    let unlanded = device
        .store
        .fields()
        .followed()
        .map_err(error)?
        .iter()
        .any(|follow| follow.stand.unlanded() && follow.up_to == Some(9));
    Ok((bound, unlanded))
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let (waited, rows, deployed, shown) = blind(dir)?;
    println!(
        "H2 blind patch of a field the row lacks: waited {waited}, {rows} rows carried, the deployment renders {deployed:?}, the row shows {shown:?}"
    );
    let written = Value::String("x".to_owned());
    for (name, unit, value, expected, pass) in [
        (
            "blind patch: its record waits on no landing",
            "records waiting",
            usize::from(waited),
            "= 0",
            !waited,
        ),
        (
            "blind patch: goes carrying no row",
            "rows carried",
            rows,
            "= 0",
            rows == 0,
        ),
        (
            "blind patch: the deployment renders what it wrote",
            "values beside it",
            usize::from(deployed != written),
            "= 0",
            deployed == written,
        ),
        (
            "blind patch: the row shows it past the feed",
            "values beside it",
            usize::from(shown.as_deref() != Some("x")),
            "= 0",
            shown.as_deref() == Some("x"),
        ),
    ] {
        println!(
            "{}",
            super::gate("H2", name, unit, (1, 1), (value, value), expected, pass)
        );
        held &= pass;
    }
    let (bound, unlanded) = newer(dir)?;
    println!(
        "H2 let-go under an older grant: the device holds bound {bound:?}, a later write stands under it {unlanded}"
    );
    let bound = bound.unwrap_or(-1);
    let pass = bound == 9 && unlanded;
    println!(
        "{}",
        super::gate(
            "H2",
            "let-go under an older grant: a page's newer grant stands",
            "bound held",
            (1, 1),
            (bound, bound),
            "= 9",
            pass
        )
    );
    Ok(held && pass)
}
