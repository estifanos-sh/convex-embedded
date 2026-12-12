//! docs/spec/sync/pages.yaml, Applied: a page landing that names the files its row already holds,
//! unchanged, finds each among those held once. Counted in the comparisons the landing's diff of
//! the row's held file ids took, a file's share: a row naming `n` files costs `n` times what a
//! file costs, never `n` times `n`.

use std::path::Path;
use std::sync::atomic::Ordering;

use storage::{EmbeddedStore, Membership, PageRow, RemoteMember, RemotePageWrite, StorageError};

use super::notes::{NOTES, hosted, open_notes, pulled};

/// A page of one row naming the `n` files `files` in order.
fn page(files: Vec<String>) -> RemotePageWrite {
    let member = RemoteMember {
        table: NOTES.to_owned(),
        server_document_id: hosted(1),
    };
    RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(vec![member.clone()]),
        projections: vec![pulled(1, 1)],
        holdings: vec![PageRow {
            member,
            files,
            grants: Vec::new(),
        }],
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    }
}

/// The comparisons the second landing of a row naming `n` files took, a file's share.
fn landed(dir: &Path, n: usize) -> Result<u64, StorageError> {
    let store: EmbeddedStore = open_notes(dir, &format!("scale-landed-{n}"))?;
    let files = (0..n).map(|at| hosted(at + 1)).collect::<Vec<_>>();
    store.remote().page().write(page(files.clone()))?;
    let before = storage::COMPARED.load(Ordering::Relaxed);
    store.remote().page().write(page(files))?;
    let compared = storage::COMPARED.load(Ordering::Relaxed) - before;
    Ok(compared / n as u64)
}

pub fn landings(dir: &Path) -> Result<bool, StorageError> {
    let n = 40;
    Ok(super::super::flat(
        "S17",
        "landed files",
        "comparisons a file named",
        n as u64,
        landed(dir, n)?,
        landed(dir, 10 * n)?,
    ))
}
