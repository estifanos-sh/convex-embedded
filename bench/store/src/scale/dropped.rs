//! `scale dropped`: a file a device stored and its application deletes, its upload ended by a bind
//! or dropped for good (docs/spec/files/upload.yaml, Twice, Bind), before the delete or after it.
//! Each way its bytes leave the store, and a file no one deletes keeps them
//! (docs/spec/files/storage.yaml, Delete).

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use storage::{
    EmbeddedStore, FileStoreInput, RunEffects, RunFinish, RunStart, StorageError, UploadLeaseWrite,
};

use super::store::notes::{convex_id, open_with};
use crate::fixture::minted;

const FILES: &str = "_storage";

/// What becomes of a stored file after its call.
#[derive(Clone, Copy)]
enum Act {
    /// The application deletes it.
    Delete,
    /// Its upload is dropped.
    Drop,
    /// Its upload binds it.
    Bind,
}

/// The files, each the acts on it in order, and whether its bytes stand after them.
const WAYS: [(&str, &[Act], bool); 6] = [
    ("left alone", &[], true),
    ("its upload dropped", &[Act::Drop], true),
    ("deleted, its upload still held", &[Act::Delete], true),
    (
        "deleted, then its upload bound",
        &[Act::Delete, Act::Bind],
        false,
    ),
    (
        "its upload dropped, then deleted",
        &[Act::Drop, Act::Delete],
        false,
    ),
    (
        "deleted, then its upload dropped",
        &[Act::Delete, Act::Drop],
        false,
    ),
];

fn act(store: &EmbeddedStore, at: usize, act: Act) -> Result<(), StorageError> {
    let id = minted(FILES, at);
    match act {
        Act::Delete => {
            store.run().start(RunStart {
                device: false,
                args: None,
                call: None,
                push: None,
            })?;
            store.run().finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects {
                    file_deletes: vec![id],
                    ..RunEffects::default()
                },
                changes: false,
            })?;
        }
        Act::Drop | Act::Bind => {
            while store
                .upload()
                .lease()
                .write(UploadLeaseWrite::Claimed {
                    now_ms: 1,
                    after: None,
                    posting: Arc::default(),
                })?
                .is_some()
            {}
            let ended = if matches!(act, Act::Drop) {
                store.upload().delete(&id)?
            } else {
                store
                    .upload()
                    .complete(&id, &convex_id(at), None, 1)?
                    .is_some()
            };
            if !ended {
                return Err(StorageError::Invariant(format!("no upload of {id}")));
            }
        }
    }
    Ok(())
}

/// Whether each file's bytes stand once its acts are done.
fn measured(dir: &Path) -> Result<Vec<bool>, StorageError> {
    let store = open_with(dir, "scale-dropped", &super::store::notes())?;
    WAYS.iter()
        .enumerate()
        .map(|(at, (_, acts, _))| {
            let stage = store.stage().open()?.stage;
            store
                .stage()
                .append(stage, format!("file {at}").as_bytes())?;
            let file = store.file().write(
                stage,
                FileStoreInput {
                    storage_id: minted(FILES, at),
                    content_type: None,
                    sha256: None,
                    created_time: 0,
                    updated_time: 0,
                },
            )?;
            for each in *acts {
                act(&store, at, *each)?;
            }
            Ok(store.file().body(&file.sha256)?.is_some())
        })
        .collect()
}

pub fn run(dir: &Path) -> ExitCode {
    let stands = match measured(dir) {
        Ok(stands) => stands,
        Err(error) => {
            eprintln!("dropped: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut pass = true;
    for ((way, _, kept), stands) in WAYS.into_iter().zip(stands) {
        let bytes = u64::from(stands);
        pass &= stands == kept;
        println!(
            "{}",
            super::gate(
                "",
                &format!("files whose bytes the store holds, of one {way}"),
                "files",
                (1, 1),
                (bytes, bytes),
                &format!("= {}", u64::from(kept)),
                stands == kept
            )
        );
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
