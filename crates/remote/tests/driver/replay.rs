use super::*;

#[test]
fn merge_rebase_retains_the_durable_envelope_without_early_acceptance() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-merge-rebase.db");
    storage::testkit::envelope_write(&store, "edit", 1, &replay_envelope_json("edit", 1), 1)
        .unwrap();
    storage::testkit::envelope_write(&store, "suffix", 2, &replay_envelope_json("suffix", 2), 2)
        .unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);

    let edit = PushEnvelope::decode(&replay_envelope_json("edit", 1)).unwrap();
    let suffix = PushEnvelope::decode(&replay_envelope_json("suffix", 2)).unwrap();
    let (edit_send, edit_result) = oneshot::channel();
    let (suffix_send, suffix_result) = oneshot::channel();
    driver.pushes.inflight.extend([
        InflightPush {
            request_id: 0,
            envelope: Box::new(edit),
            direct: false,
            result: edit_result,
            sent_at: 0,
            consumed_seq: 0,
        },
        InflightPush {
            request_id: 0,
            envelope: Box::new(suffix),
            direct: false,
            result: suffix_result,
            sent_at: 0,
            consumed_seq: 0,
        },
    ]);

    edit_send.send(rebase_push_result("edit")).unwrap();
    let tick = driver.settle().unwrap();

    assert_eq!(tick.push_rebases, 1);
    assert_eq!(tick.push_accepted, 0);
    assert_eq!(tick.pushed, 0);
    assert!(tick.settlements.is_empty(), "rebase is not terminal");

    assert_eq!(driver.pushes.inflight.len(), 1);
    assert!(driver.pushes.replay.is_discarding());
    assert!(driver.pushes.replay.is_waiting_for_remote_write());

    suffix_send.send(rebase_push_result("suffix")).unwrap();
    let drained = driver.settle().unwrap();
    assert_eq!(drained, RemoteTick::default());
    assert!(driver.pushes.inflight.is_empty());
    assert!(!driver.pushes.replay.is_discarding());

    let durable = store.remote().envelope().list(10).unwrap();
    assert_eq!(durable.len(), 2);
    let front = PushEnvelope::decode(&durable[0]).unwrap();
    assert_eq!(front.mutation_id, "edit");
    assert_eq!(front.commit_seq, 1);
}

#[test]
fn conflict_drains_the_invalidated_inflight_window_before_dispatching_again() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-conflict-invalidates-window.db");
        storage::testkit::envelope_write(&store, "first", 1, &replay_envelope_json("first", 1), 1)
            .unwrap();
        storage::testkit::envelope_write(
            &store,
            "suffix",
            2,
            &replay_envelope_json("suffix", 2),
            2,
        )
        .unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        let first = PushEnvelope::decode(&replay_envelope_json("first", 1)).unwrap();
        // This suffix models the already-sent merge request whose speculative base depended on
        // the front mutation. Its durable form remains authoritative and is intentionally not
        // rewritten while the original response is still in flight.
        let suffix = PushEnvelope::decode(&merge_envelope_json("suffix", 2, 1)).unwrap();
        let (first_send, first_result) = oneshot::channel();
        let (suffix_send, suffix_result) = oneshot::channel();
        driver.pushes.inflight.extend([
            InflightPush {
                request_id: 0,
                envelope: Box::new(first),
                direct: false,
                result: first_result,
                sent_at: 0,
                consumed_seq: 0,
            },
            InflightPush {
                request_id: 0,
                envelope: Box::new(suffix),
                direct: false,
                result: suffix_result,
                sent_at: 0,
                consumed_seq: 0,
            },
        ]);

        first_send.send(conflict_push_result("first")).unwrap();
        let conflict = driver.settle().unwrap();

        assert_eq!(conflict.push_conflicts, 1);
        assert_eq!(conflict.settlements.len(), 1);
        let settlement = &conflict.settlements[0];
        assert_eq!(settlement.mutation_id, "first");
        assert_eq!(settlement.function, "documents:write");
        assert_eq!(settlement.outcome.as_str(), "conflict");
        assert_eq!(settlement.outcome.code(), Some("EMBEDDED_CONFLICT"));
        assert!(settlement.retained_revisions.is_empty());
        assert!(driver.pushes.replay.is_invalidated());
        assert_eq!(driver.pushes.inflight.len(), 1);
        assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);

        let dispatched = driver.dispatch().await.unwrap();
        assert_eq!(dispatched.push_attempted, 0);
        assert_eq!(driver.pushes.inflight.len(), 1);
        assert_eq!(sent_mutation_frames(&trace), 0);

        suffix_send.send(rebase_push_result("suffix")).unwrap();
        let rebase = driver.settle().unwrap();
        assert_eq!(rebase.push_rebases, 1);
        assert!(rebase.settlements.is_empty(), "rebase is not terminal");
        assert!(driver.pushes.replay.is_waiting_for_remote_write());
        assert!(!driver.pushes.replay.is_invalidated());
        assert!(driver.pushes.inflight.is_empty());
        assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);
    });
}

#[test]
fn rejected_replay_reuse_rotates_only_the_attempt_and_redispatches_after_the_suffix() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-replay-attempt-rotation.db");
        let front_json = replay_envelope_json("edit", 1);
        storage::testkit::envelope_write(&store, "edit", 1, &front_json, 1).unwrap();
        storage::testkit::envelope_write(
            &store,
            "suffix",
            2,
            &replay_envelope_json("suffix", 2),
            2,
        )
        .unwrap();
        let front = PushEnvelope::decode(&front_json).unwrap();
        let logical_fingerprint = front.logical_fingerprint.clone();
        let suffix = PushEnvelope::decode(&replay_envelope_json("suffix", 2)).unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        let (front_send, front_result) = oneshot::channel();
        let (suffix_send, suffix_result) = oneshot::channel();
        driver.pushes.inflight.extend([
            InflightPush {
                request_id: 0,
                envelope: Box::new(front),
                direct: false,
                result: front_result,
                sent_at: 0,
                consumed_seq: 0,
            },
            InflightPush {
                request_id: 0,
                envelope: Box::new(suffix),
                direct: false,
                result: suffix_result,
                sent_at: 0,
                consumed_seq: 0,
            },
        ]);

        front_send.send(mutation_reuse_result("rejected")).unwrap();
        let rotated = driver.settle().unwrap();
        assert_eq!(rotated, RemoteTick::default());
        assert!(!driver.pushes.replay.is_waiting_for_remote_write());
        assert!(driver.pushes.replay.is_discarding());
        assert_eq!(driver.pushes.inflight.len(), 1);

        let durable = store.remote().envelope().list(10).unwrap();
        assert_eq!(durable.len(), 2);
        let rotated_front = PushEnvelope::decode(&durable[0]).unwrap();
        assert_eq!(rotated_front.mutation_id, "edit");
        assert_ne!(rotated_front.replay_id, "edit");
        assert!(rotated_front.replay_id.starts_with("replay:"));
        assert_eq!(rotated_front.logical_fingerprint, logical_fingerprint);

        suffix_send.send(rebase_push_result("suffix")).unwrap();
        driver.settle().unwrap();
        assert!(driver.pushes.inflight.is_empty());
        assert!(!driver.pushes.replay.is_discarding());
        assert_eq!(store.remote().envelope().list(10).unwrap().len(), 2);

        driver.session.connected = true;
        let dispatched = driver.dispatch().await.unwrap();
        assert_eq!(dispatched.push_attempted, 2);
        assert_eq!(driver.pushes.inflight.len(), 2);
        assert_eq!(sent_mutation_frames(&trace), 2);

        let envelope = &driver.pushes.inflight[0].envelope;
        assert_eq!(envelope.mutation_id, "edit");
        assert_eq!(envelope.replay_id, rotated_front.replay_id);
    });
}

/// A replica restored from an older copy of its store replays what the deployment already
/// settled and reclaimed. It settles those envelopes as reclaimed, takes a fresh replica id, and
/// pushes the rest under it; it never retries into the refusal.
#[test]
fn a_reclaimed_replay_rotates_the_replica_and_settles_what_the_deployment_consumed() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-replay-reclaimed.db");
        for (mutation_id, commit_seq) in [("old-1", 1), ("old-2", 2), ("new", 5)] {
            storage::testkit::envelope_write(
                &store,
                mutation_id,
                commit_seq,
                &replay_envelope_json(mutation_id, commit_seq),
                1,
            )
            .unwrap();
        }
        let restored = store.replica().id().unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        let (send, result) = oneshot::channel();
        driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Box::new(PushEnvelope::decode(&replay_envelope_json("old-1", 1)).unwrap()),
            direct: false,
            result,
            sent_at: 0,
            consumed_seq: 0,
        });

        send.send(replay_reclaimed_result(2)).unwrap();
        let tick = driver.settle().unwrap();

        assert_ne!(store.replica().id().unwrap(), restored);
        let durable = store.remote().envelope().list(10).unwrap();
        assert_eq!(durable.len(), 1);
        assert_eq!(
            PushEnvelope::decode(&durable[0]).unwrap().mutation_id,
            "new"
        );
        assert_eq!(
            tick.settlements
                .iter()
                .map(|settlement| (settlement.mutation_id.as_str(), settlement.outcome))
                .collect::<Vec<_>>(),
            vec![
                (
                    "old-1",
                    remote::RemoteMutationOutcome::Rejected(remote::push::RejectionCode::Reclaimed)
                ),
                (
                    "old-2",
                    remote::RemoteMutationOutcome::Rejected(remote::push::RejectionCode::Reclaimed)
                ),
            ],
        );

        driver.session.connected = true;
        driver.dispatch().await.unwrap();
        assert_eq!(driver.pushes.inflight.len(), 1);
        assert_eq!(driver.pushes.inflight[0].envelope.mutation_id, "new");
        assert_eq!(sent_mutation_frames(&trace), 1);
    });
}

#[test]
fn applied_replay_reuse_fails_closed_without_rotating_the_attempt() {
    let trace = Arc::new(Mutex::new(TransportTrace::default()));
    let transport = TraceTransport { trace };
    let store = test_store("remote-applied-replay-reuse.db");
    let envelope_json = replay_envelope_json("edit", 1);
    storage::testkit::envelope_write(&store, "edit", 1, &envelope_json, 1).unwrap();
    let envelope = PushEnvelope::decode(&envelope_json).unwrap();
    let mut driver = test_driver(Arc::clone(&store), transport);
    let (send, result) = oneshot::channel();
    driver.pushes.inflight.push_back(InflightPush {
        request_id: 0,
        envelope: Box::new(envelope),
        direct: false,
        result,
        sent_at: 0,
        consumed_seq: 0,
    });

    send.send(mutation_reuse_result("applied")).unwrap();
    assert!(matches!(
        driver.settle(),
        Err(RemoteError::Protocol(message)) if message.contains("Mutation ID was reused")
    ));
    let durable = store.remote().envelope().list(1).unwrap();
    assert_eq!(PushEnvelope::decode(&durable[0]).unwrap().replay_id, "edit");
}
