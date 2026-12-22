//! docs/spec/mutations/revisions.yaml, Archive; docs/spec/sync/pages.yaml, Dropped: the landed copy
//! a held page lets go of under a pending write, kept for that write's archive.

use std::path::Path;

use storage::{
    AuthoritativeRow, Membership, Rejection, RemoteIdMap, RemoteMember, RemotePageWrite,
    RemoteRowTarget, RemoteSettlementOutcome, StorageError, Value,
};
use value::Object;

use super::{NOTES, convex_id, keeping, mutate, note, open_with, put, settle};

/// What the copy kept of note 0 read as: after a page dropped it, landed it again with other plain
/// fields and dropped it once more, the second landing's; after another write's settlement then
/// named it deleted, still that; and once the write over it settled refused, while another row's
/// write still pends, none.
pub struct Removed {
    pub relanded: bool,
    pub deleted: bool,
    pub released: bool,
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: a landing, its drops and relanding, a delete and a refusal"
)]
pub fn removed(dir: &Path) -> Result<Removed, StorageError> {
    let store = open_with(dir, "scale-removed", &keeping())?;
    store.outbox().carried()?;
    let row = |fields: &[(&str, &str)]| {
        let mut object = Object::new();
        object.insert("_creationTime", Value::Float64(1.0));
        for (name, value) in fields {
            object.insert(*name, Value::String((*value).to_owned()));
        }
        value::Shared::from(&Value::Object(object))
    };
    let page = |listed: bool, row: Option<value::Shared>, hash: &str| {
        let projections = row
            .map(|row| AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: Some(note(0)),
                server_document_id: convex_id(0),
                plain_hash: hash.to_owned(),
                row: Some(row),
                logical_clock: Some(1),
                received_time: 1,
            })
            .into_iter()
            .collect();
        store.remote().page().write(RemotePageWrite {
            subscription: "page:removed".to_owned(),
            members: Membership::Whole(if listed {
                vec![RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: convex_id(0),
                }]
            } else {
                Vec::new()
            }),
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
        })
    };
    let kept = |text: &str, kind: Option<&str>| -> Result<bool, StorageError> {
        Ok(
            match store.remote().doc().removed_landed(NOTES, &note(0))? {
                Some(Value::Object(landed)) => {
                    landed.get("text") == Some(&Value::String(text.to_owned()))
                        && landed.get("kind")
                            == kind.map(|kind| Value::String(kind.to_owned())).as_ref()
                }
                _ => false,
            },
        )
    };
    page(true, Some(row(&[("text", "v1")])), "h1")?;
    let mine = mutate(&store, "mine", 1, false)?;
    put(&store, "other", 5)?;
    let deleting = put(&store, "deleting", 6)?;
    page(false, None, "h1")?;
    page(true, Some(row(&[("text", "v2"), ("kind", "new")])), "h2")?;
    page(false, None, "h2")?;
    let relanded = kept("v2", Some("new"))?;
    settle(
        &store,
        "deleting",
        deleting,
        RemoteSettlementOutcome::Applied {
            ids: vec![RemoteIdMap {
                table: NOTES.to_owned(),
                server_document_id: convex_id(6),
                local_document_id: note(6),
            }],
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: vec![AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: Some(note(0)),
                server_document_id: convex_id(0),
                plain_hash: "h3".to_owned(),
                row: None,
                logical_clock: Some(2),
                received_time: 2,
            }],
            revisions: std::sync::Arc::from(Vec::new()),
            committed_at: Some(2),
        },
    )?;
    let deleted = kept("v2", Some("new"))?;
    settle(
        &store,
        "mine",
        mine,
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Rejected,
            schedules: Vec::new(),
            targets: vec![RemoteRowTarget {
                table: NOTES,
                local_document_id: note(0).into(),
                retain: true,
            }],
            projections: Vec::new(),
        },
    )?;
    let released = store
        .remote()
        .doc()
        .removed_landed(NOTES, &note(0))?
        .is_none();
    store.close()?;
    Ok(Removed {
        relanded,
        deleted,
        released,
    })
}
