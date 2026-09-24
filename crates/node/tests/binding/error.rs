use remote::RemoteError;
use storage::StorageError;

use node::testkit::binding::remote_error;

#[test]
fn remote_storage_commit_indeterminate_keeps_registered_code() {
    let error = RemoteError::Storage(StorageError::CommitIndeterminate(Box::new(
        StorageError::Unsatisfiable("commit result unavailable".to_owned()),
    )));
    assert!(remote_error(error)
        .reason
        .starts_with("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] "));
}

#[test]
fn remote_protocol_error_uses_registered_replication_code() {
    assert!(remote_error(RemoteError::Protocol("bad page".to_owned()))
        .reason
        .starts_with("[convex-embedded:EMBEDDED_REPLICATION] "));
}
