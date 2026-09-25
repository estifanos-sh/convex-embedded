use binding::Failure;
use remote::RemoteError;
use storage::StorageError;

#[test]
fn remote_storage_commit_indeterminate_keeps_registered_code() {
    let error = RemoteError::Storage(StorageError::CommitIndeterminate(Box::new(
        StorageError::Unsatisfiable("commit result unavailable".to_owned()),
    )));
    assert!(Failure::from(error)
        .0
        .starts_with("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] "));
}

#[test]
fn remote_protocol_error_uses_registered_replication_code() {
    assert!(Failure::from(RemoteError::Protocol("bad page".to_owned()))
        .0
        .starts_with("[convex-embedded:EMBEDDED_REPLICATION] "));
}
