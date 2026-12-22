//! `scale archived`: a refused write's archive over a row a held page let go of
//! (docs/spec/mutations/revisions.yaml, Archive, Named; docs/spec/sync/pages.yaml, Dropped): the
//! landed copy kept for it follows the row's newest landing and goes with the row's last write,
//! and a collaborative field at a nested path is read, set and cleared at that path.

use std::process::ExitCode;

pub fn run(dir: &std::path::Path) -> ExitCode {
    let removed = match super::store::removed(dir) {
        Ok(removed) => removed,
        Err(error) => {
            eprintln!("archived: {error}");
            return ExitCode::FAILURE;
        }
    };
    let (roomed, refused) = storage::archived_nested();
    let mut pass = true;
    for (item, name, held) in [
        (
            "B1",
            "a dropped row landed again with other plain fields and dropped once more keeps the second landing",
            removed.relanded,
        ),
        (
            "B2",
            "the deployment's delete after a drop keeps the copy the drop kept",
            removed.deleted,
        ),
        (
            "B3",
            "the copy goes with the row's last pending write, another row's still pending",
            removed.released,
        ),
        (
            "A3",
            "a room archive keeps a write's own text at meta.title, the landed meta.m beside it, no meta.title key",
            roomed,
        ),
        (
            "A3",
            "a refused revision takes the let-go text at meta.title, never the held one or a meta.title key",
            refused,
        ),
    ] {
        pass &= held;
        println!(
            "{}",
            super::gate(item, name, "runs", (1, 1), (held, held), "= true", held)
        );
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
