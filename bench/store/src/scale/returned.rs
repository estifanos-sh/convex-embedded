//! `scale returned`: the keys a run's withheld probe reads for each row it read, a page landing
//! every row (docs/spec/queries/watches.yaml, Upgraded), at `n` and `10n` rows.

use std::path::Path;
use std::process::ExitCode;

use storage::{
    AuthoritativeRow, EmbeddedStore, Membership, RemoteMember, RemotePageWrite, StorageError,
};
use value::{Object, Value};

use super::store::{NOTES, note, notes, open_with};

const ROWS: usize = 100;

pub fn run() -> ExitCode {
    let dir = std::env::temp_dir().join("device-harness");
    match (probed(&dir, ROWS), probed(&dir, 10 * ROWS)) {
        (Ok(small), Ok(large)) => {
            let pass = super::linear(
                "W1",
                "a run's withheld probe: keys read over the rows it read",
                "keys",
                ROWS as u64,
                small,
                large,
            );
            if pass {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        (Err(error), _) | (_, Err(error)) => {
            eprintln!("returned: {error}");
            ExitCode::FAILURE
        }
    }
}

fn probed(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store = open_with(dir, &format!("scale-returned-{n}"), &notes())?;
    landed(&store, n)?;
    let ids: Vec<String> = (0..n).map(note).collect();
    let read: Vec<(&str, &str)> = ids.iter().map(|id| (NOTES, id.as_str())).collect();
    let awake = |_: &str| true;
    let mut withheld = false;
    let counted = storage::operated(&mut || {
        withheld = store
            .result()
            .withheld(Some("unwatched"), &read, Some(&awake))?;
        Ok(())
    })?;
    if withheld {
        return Err(StorageError::Invariant(
            "a row an awake page returns read as withheld".to_owned(),
        ));
    }
    Ok(counted
        .values()
        .map(|[reads, writes, scans]| reads + writes + scans)
        .sum())
}

fn landed(store: &EmbeddedStore, n: usize) -> Result<(), StorageError> {
    let projections: Vec<AuthoritativeRow> = (0..n)
        .map(|at| {
            let mut object = Object::new();
            object.insert("_creationTime", Value::Float64(1.0));
            object.insert("text", Value::String(format!("{at}")));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: Some(note(at)),
                server_document_id: format!("{at:032x}"),
                plain_hash: format!("h{at}"),
                row: Some(value::Shared::from(&Value::Object(object))),
                logical_clock: Some(1),
                received_time: 1,
            }
        })
        .collect();
    store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "page:returned".to_owned(),
        members: Membership::Whole(
            projections
                .iter()
                .map(|row| RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections,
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
    })?;
    Ok(())
}
