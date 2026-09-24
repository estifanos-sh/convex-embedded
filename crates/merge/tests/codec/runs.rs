use merge::change::*;

/// Consecutive scalars of one insertion are one run; a skipped scalar or another insertion
/// starts the next, and the runs expand back to exactly the ids they were built from.
#[test]
fn scalar_runs_coalesce_consecutive_scalars_of_one_insertion() {
    let ids = [
        "alice:1:0/0",
        "alice:1:0/1",
        "alice:1:0/2",
        "alice:1:0/4",
        "bob:2:0/0",
        "bob:2:0/1",
    ];
    let runs = ScalarRun::coalesce(ids).expect("well-formed ids");
    assert_eq!(
        runs.iter()
            .map(|run| (run.operation_id.as_str(), run.scalar_offset, run.count))
            .collect::<Vec<_>>(),
        [("alice:1:0", 0, 3), ("alice:1:0", 4, 1), ("bob:2:0", 0, 2)]
    );
    assert_eq!(
        runs.iter().flat_map(ScalarRun::ids).collect::<Vec<_>>(),
        ids
    );
    assert!(ScalarRun::coalesce(["alice:1:0"]).is_err());
    assert!(ScalarRun::coalesce(["alice:1:0/x"]).is_err());
}
