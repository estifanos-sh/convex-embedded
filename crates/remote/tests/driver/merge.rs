use super::*;

#[test]
fn receipt_digest_covers_prepared_merge_bytes_and_distinguishes_equal_cursors() {
    let page =
        documents_merge_effect_pull("srv1", vec![remote_effect("effect", "same", &[1, 2, 3])]);
    let first = WriteQueue::receipt(&page).unwrap();
    let mut changed = page;
    changed.merge[0].effects[0].payload[0] = 9;
    let second = WriteQueue::receipt(&changed).unwrap();

    assert_ne!(first.page_id, second.page_id);
}

#[test]
fn causal_pages_reject_reordered_cursors_and_reused_effect_ids() {
    let first = remote::pull::PullEffect {
        effect_id: "effect-1".to_owned(),
        cursor: "cursor-1".to_owned(),
        bytes: vec![1],
        hash: remote::codec::sha256_hex(&[1]),
    };
    let mut effects = Vec::new();
    append_causal_effects(vec![first.clone()], &mut effects).unwrap();
    let reordered = remote::pull::PullEffect {
        cursor: "cursor-0".to_owned(),
        ..first.clone()
    };
    assert!(append_causal_effects(vec![reordered], &mut effects).is_err());
    let duplicate = remote::pull::PullEffect {
        cursor: "cursor-2".to_owned(),
        ..first
    };
    assert!(append_causal_effects(vec![duplicate], &mut effects).is_err());
    let same_commit = remote::pull::PullEffect {
        effect_id: "effect-2".to_owned(),
        cursor: "cursor-1".to_owned(),
        bytes: vec![2],
        hash: remote::codec::sha256_hex(&[2]),
    };
    append_causal_effects(vec![same_commit], &mut effects)
        .expect("the effects one commit applied share its cursor");
    assert_eq!(effects.len(), 2);
}

/// The deployment pages a tail 512 effects at a time and folds it only once the rewrite is paid
/// for, so the tail of a large document spans pages; the fetch accumulates them all.
#[test]
fn a_tail_spanning_several_hosted_pages_is_accumulated() {
    let mut effects = Vec::new();
    for page in 0..2 {
        let incoming = (0..512)
            .map(|index| remote::pull::PullEffect {
                effect_id: format!("effect-{page}-{index}"),
                cursor: format!("{:020}", page * 512 + index),
                bytes: vec![1],
                hash: remote::codec::sha256_hex(&[1]),
            })
            .collect();
        append_causal_effects(incoming, &mut effects).expect("a tail spanning pages");
    }
    assert_eq!(effects.len(), 1_024);
}

#[test]
fn checkpoint_chunks_span_17_33_and_hosted_maximum_boundaries() {
    let chunks = u8::try_from(remote::driver::testkit::MAX_CHECKPOINT_CHUNKS).unwrap();
    let expected = (0..chunks).collect::<Vec<_>>();
    let mut assembled = Vec::new();
    let mut ordinal = 0;
    let mut chunk_count = 0;

    append_checkpoint_chunks(
        checkpoint_chunks(&expected[..17], 0),
        &mut assembled,
        &mut ordinal,
        &mut chunk_count,
    )
    .unwrap();
    assert_eq!(ordinal, 17);

    append_checkpoint_chunks(
        checkpoint_chunks(&expected[17..33], 17),
        &mut assembled,
        &mut ordinal,
        &mut chunk_count,
    )
    .unwrap();
    assert_eq!(ordinal, 33);

    append_checkpoint_chunks(
        checkpoint_chunks(&expected[33..], 33),
        &mut assembled,
        &mut ordinal,
        &mut chunk_count,
    )
    .unwrap();
    assert_eq!(ordinal, remote::driver::testkit::MAX_CHECKPOINT_CHUNKS);
    assert_eq!(assembled, expected);

    let mut overflow_bytes = Vec::new();
    let mut overflow_ordinal = 0;
    let mut overflow_count = 0;
    assert!(append_checkpoint_chunks(
        checkpoint_chunks(
            &(0..=u8::try_from(remote::driver::testkit::MAX_CHECKPOINT_CHUNKS).unwrap())
                .collect::<Vec<_>>(),
            0,
        ),
        &mut overflow_bytes,
        &mut overflow_ordinal,
        &mut overflow_count,
    )
    .is_err());
}

#[test]
fn checkpoint_chunks_accept_the_full_hosted_compaction_limit() {
    let mut remaining = remote::driver::testkit::MAX_CHECKPOINT_BYTES;
    let chunks = (0..remote::driver::testkit::MAX_CHECKPOINT_CHUNKS)
        .map(|ordinal| {
            let size = remaining.min(remote::driver::testkit::MAX_CHECKPOINT_CHUNK_BYTES);
            remaining -= size;
            let bytes = vec![u8::try_from(ordinal).unwrap(); size];
            remote::pull::CheckpointChunk {
                ordinal,
                hash: remote::codec::sha256_hex(&bytes),
                bytes,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(remaining, 0);

    let mut assembled = Vec::new();
    let mut ordinal = 0;
    let mut chunk_count = 0;
    append_checkpoint_chunks(chunks, &mut assembled, &mut ordinal, &mut chunk_count).unwrap();
    assert_eq!(ordinal, remote::driver::testkit::MAX_CHECKPOINT_CHUNKS);
    assert_eq!(
        assembled.len(),
        remote::driver::testkit::MAX_CHECKPOINT_BYTES
    );
}

#[test]
fn a_dispatched_push_carries_the_queued_merge_read_witness_to_the_hosted_wire() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_merge_store("remote-merge-read-witness.db");
        store
            .remote()
            .page()
            .write(&documents_page_write("srv1"))
            .unwrap();
        let local_id = storage::testkit::parse_docs(
            &store
                .doc()
                .page()
                .read(&storage::ReadSpec {
                    table: "documents".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        )[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();
        storage::testkit::envelope_write(
            &store,
            "witness",
            1,
            &merge_witness_envelope_json(
                &local_id,
                &serde_json::json!([
                    { "field": "body", "epoch": 4, "cursor": "cursor-7" },
                    { "field": "title", "epoch": 0 },
                ]),
            ),
            1,
        )
        .unwrap();

        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;
        driver.dispatch().await.unwrap();
        let prepared = &driver.pushes.inflight[0].envelope;
        let remote::push::BaseVersion::Point { id, merge, .. } = &prepared.read_set[0] else {
            panic!("the queued witness is a point read");
        };
        assert_eq!(id, "srv1", "the point witness is remapped to its hosted id");
        assert_eq!(
            merge,
            &[
                remote::push::MergeReadWitness {
                    field: "body".to_owned(),
                    epoch: 4,
                    cursor: Some("cursor-7".to_owned()),
                },
                remote::push::MergeReadWitness {
                    field: "title".to_owned(),
                    epoch: 0,
                    cursor: None,
                },
            ]
        );

        let args = prepared
            .args(&remote::push::ReplicaId::decode([1; 16]).unwrap(), 0)
            .unwrap();
        let Value::Object(request) = &args["request"] else {
            panic!("the request is an object");
        };
        let Value::Array(reads) = &request["reads"] else {
            panic!("reads is an array");
        };
        let Value::Object(point) = &reads[0] else {
            panic!("the point witness is an object");
        };
        assert_eq!(
            point["merge"],
            Value::Array(vec![
                Value::Object(BTreeMap::from([
                    ("field".to_owned(), Value::String("body".to_owned())),
                    ("epoch".to_owned(), Value::Float64(4.0)),
                    ("cursor".to_owned(), Value::String("cursor-7".to_owned())),
                ])),
                Value::Object(BTreeMap::from([
                    ("field".to_owned(), Value::String("title".to_owned())),
                    ("epoch".to_owned(), Value::Float64(0.0)),
                ])),
            ])
        );
    });
}

#[test]
fn a_dispatched_push_re_witnesses_merge_fields_from_the_local_manifest() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_merge_store("remote-merge-witness-refresh.db");
        store
            .remote()
            .page()
            .write(&documents_page_write("srv1"))
            .unwrap();
        let local_id = storage::testkit::parse_docs(
            &store
                .doc()
                .page()
                .read(&storage::ReadSpec {
                    table: "documents".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        )[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();
        storage::testkit::envelope_write(
            &store,
            "witness",
            1,
            &merge_witness_envelope_json(
                &local_id,
                &serde_json::json!([
                    { "field": "body", "epoch": 4, "cursor": "cursor-7" },
                    { "field": "title", "epoch": 0 },
                ]),
            ),
            1,
        )
        .unwrap();
        // A pull integrated more of `body` after the group was authored; `title` has no manifest.
        storage::testkit::manifest_write(
            &store,
            &storage::MergeFieldManifest {
                table: "documents".to_owned(),
                row_id: local_id.clone(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                epoch: 4,
                version: 1,
                frontier: Vec::new(),
                accepted_frontier: Vec::new(),
                accepted_cursor: Some("cursor-9".to_owned()),
                checkpoint: None,
                held: true,
            },
        )
        .unwrap();

        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;
        driver.dispatch().await.unwrap();
        let prepared = &driver.pushes.inflight[0].envelope;
        let remote::push::BaseVersion::Point { merge, .. } = &prepared.read_set[0] else {
            panic!("the queued witness is a point read");
        };
        assert_eq!(
        merge,
        &[
            remote::push::MergeReadWitness {
                field: "body".to_owned(),
                epoch: 4,
                cursor: Some("cursor-9".to_owned()),
            },
            remote::push::MergeReadWitness {
                field: "title".to_owned(),
                epoch: 0,
                cursor: None,
            },
        ],
        "the dispatched witness names what the local manifest has integrated, and an unmanifested field keeps its authored witness"
    );
        let queued = store.remote().envelope().list(1).unwrap();
        let queued: serde_json::Value = serde_json::from_str(&queued[0]).unwrap();
        assert_eq!(
            queued["reads"][0]["merge"][0]["cursor"], "cursor-7",
            "the durable envelope keeps the authored witness"
        );
    });
}

#[test]
fn an_envelope_from_an_earlier_release_is_sent_under_the_current_runtime() {
    crate::task::block_on(async move {
        for (name, schema_hash, module_graph_hash) in [
            ("schema", "prior-schema", "local"),
            ("modules", "local", "prior-modules"),
        ] {
            let trace = Arc::new(Mutex::new(TransportTrace::default()));
            let transport = TraceTransport {
                trace: Arc::clone(&trace),
            };
            let store = test_store(&format!("remote-prior-release-envelope-{name}.db"));
            let mut queued: serde_json::Value =
                serde_json::from_str(&replay_envelope_json("queued", 1)).unwrap();
            queued["clientRuntime"]["schemaHash"] =
                serde_json::Value::String(schema_hash.to_owned());
            queued["clientRuntime"]["moduleGraphHash"] =
                serde_json::Value::String(module_graph_hash.to_owned());
            storage::testkit::envelope_write(&store, "queued", 1, &queued.to_string(), 1).unwrap();
            let mut driver = test_driver(Arc::clone(&store), transport);
            driver.session.connected = true;

            driver.dispatch().await.unwrap();

            assert_eq!(sent_mutation_frames(&trace), 1);
            assert!(!driver.pushes.inflight.is_empty());
        }
    });
}

#[test]
fn an_envelope_with_an_unknown_contract_is_preserved_and_not_sent() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = test_store("remote-newer-protocol-envelope.db");
        let mut queued: serde_json::Value =
            serde_json::from_str(&replay_envelope_json("queued", 1)).unwrap();
        queued["clientRuntime"]["contractId"] = serde_json::json!("sha256:unknown-contract");
        storage::testkit::envelope_write(&store, "queued", 1, &queued.to_string(), 1).unwrap();
        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;

        let error = driver
            .pushes
            .dispatch(&mut driver.session)
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            RemoteError::DeploymentMismatch(message) if message.contains("update the app")
        ));
        assert_eq!(sent_mutation_frames(&trace), 0);
        assert_eq!(
            store.remote().envelope().list(1).unwrap(),
            vec![queued.to_string()]
        );
    });
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
fn merge_rebase_retry_redispatches_the_same_mutation_and_settles_without_a_duplicate_frame() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_merge_store("remote-merge-rebase-retry.db");

        store
            .remote()
            .page()
            .write(&documents_page_write("srv1"))
            .unwrap();
        let page = store
            .doc()
            .page()
            .read(&storage::ReadSpec {
                table: "documents".to_owned(),
                ..storage::ReadSpec::default()
            })
            .unwrap();
        let local_id = storage::testkit::parse_docs(&page)[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let initial_payload = minted_initial("remote-merge-rebase-mint.db");
        let pending = storage::testkit::intent_apply(
            &store,
            &storage::MergeRepositoryIntent {
                effect_id: "edit:effect".to_owned(),
                actor_id: "00000000000000000000000000000001".to_owned(),
                table: "documents".to_owned(),
                row_id: local_id.clone(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                // A splice that inserts nothing and retracts nothing contributes no operation, so
                // there is no group to author and no effect to retry. The rebase this test drives
                // needs a real pending edit.
                intent: storage::MergeRepositoryIntentKind::Operation(
                    storage::MergeOperation::Plan {
 plan: r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"start"},"text":"z"}],"result":{"type":"null"}}"#.to_owned(),
 group: None,
 },
                ),
                created_time: 2,
            },
        )
        .unwrap()
        .expect("the splice authors a pending effect");

        let mut envelope: serde_json::Value = serde_json::from_str(&merge_row_envelope_json(
            "edit",
            1,
            &local_id,
            &pending.hash,
        ))
        .unwrap();
        envelope["merge"][0]["intent"] = pending.intent.clone().unwrap();
        envelope["merge"][0]["actorId"] = pending.actor_id.clone().unwrap().into();
        envelope["merge"][0]["epoch"] = pending.epoch.into();
        storage::testkit::envelope_write(&store, "edit", 1, &envelope.to_string(), 1).unwrap();

        let mut driver = test_driver(Arc::clone(&store), transport);

        let staged = PushEnvelope::decode(&store.remote().envelope().list(1).unwrap()[0]).unwrap();
        let (edit_send, edit_result) = oneshot::channel();
        driver.pushes.inflight.push_back(InflightPush {
            request_id: 0,
            envelope: Arc::new(staged),
            direct: false,
            result: edit_result,
            answered: None,
            sent_at: 0,
            consumed_seq: 0,
        });
        edit_send.send(rebase_push_result("edit")).unwrap();
        let rebase = driver.settle().unwrap();
        assert_eq!(rebase.push_rebases, 1);
        assert!(driver.pushes.inflight.is_empty());
        assert!(driver.pushes.replay.is_waiting_for_remote_write());
        assert_eq!(store.remote().envelope().list(10).unwrap().len(), 1);

        let page = documents_merge_effect_pull(
            "srv1",
            vec![remote_effect(
                "remote:initial",
                "cursor-1",
                &initial_payload,
            )],
        );
        let receipt = WriteQueue::receipt(&page).unwrap();
        driver.subscriptions.writes.stage_last(PendingRemoteWrite {
            pull_changes: 0,
            subscription: "documents:read:{}".to_owned(),
            write: RemoteWrite::Held(Box::new(HeldWrite {
                page,
                receipt,
                record: held_record("documents:read:{}"),
            })),
        });
        driver.subscriptions.start_next_write(
            &driver.session,
            &driver.pushes,
            WriteAdmission::Next,
        );
        assert!(driver.pushes.replay.is_waiting_for_remote_write());
        driver.drive_write(WriteAdmission::Next).await.unwrap();
        assert_eq!(
            store
                .merge()
                .manifest()
                .read(&storage::FieldAt::new("documents", &local_id, "body"))
                .unwrap()
                .and_then(|manifest| manifest.accepted_cursor),
            Some("cursor-1".to_owned()),
            "the authoritative pull advances the accepted append cursor"
        );
        assert!(!driver.pushes.replay.is_waiting_for_remote_write());
        driver.session.connected = true;

        driver.dispatch().await.unwrap();

        assert_eq!(driver.pushes.inflight.len(), 1);
        let prepared = &driver.pushes.inflight[0].envelope;
        assert_eq!(prepared.mutation_id, "edit");
        assert_eq!(prepared.commit_seq, 1);
        assert_eq!(prepared.merge.len(), 1);
        let prepared_hash = prepared.merge[0].hash.clone();
        let prepared_row_id = prepared.merge[0].row_id.clone();
        let prepared_effect_id = prepared.merge[0].effect_id.clone();
        assert_eq!(
            sent_mutation_frames(&trace),
            1,
            "re-dispatch sends exactly one mutation frame for the retained envelope"
        );

        let request_id = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .find_map(|message| match message {
                ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .expect("re-dispatch emits a mutation frame");
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .extend(covering_mutation_events(
                request_id,
                applied_push_result_with_merge(
                    "edit",
                    &prepared_row_id,
                    &prepared_effect_id,
                    "cursor-2",
                    &prepared_hash,
                ),
            ));

        driver.receive_once(Duration::ZERO).await.unwrap();
        driver.receive_once(Duration::ZERO).await.unwrap();

        assert!(
            driver.pushes.inflight.is_empty(),
            "the applied settlement drains the retained envelope from the inflight window"
        );
        assert!(
            store.remote().envelope().list(10).unwrap().is_empty(),
            "the durable envelope is removed once the retry settles applied"
        );
        assert_eq!(
        store
            .merge()
            .manifest()
            .read(&storage::FieldAt::new("documents", &local_id, "body"))
            .unwrap()
            .and_then(|manifest| manifest.accepted_cursor),
        Some("cursor-1".to_owned()),
        "a settlement places the own effect but observes nothing; only a pull advances the cursor"
    );
        assert_eq!(
            sent_mutation_frames(&trace),
            1,
            "no duplicate mutation frame is sent beyond the single legitimate re-dispatch"
        );
    });
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one linear scenario reads best unsplit"
)]
fn applied_merge_replay_drains_after_pull_already_observed_the_accepted_head() {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let store = documents_merge_store("remote-merge-applied-replay-observed.db");
        store
            .remote()
            .page()
            .write(&documents_page_write("srv1"))
            .unwrap();
        let local_id = storage::testkit::parse_docs(
            &store
                .doc()
                .page()
                .read(&storage::ReadSpec {
                    table: "documents".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        )[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let initial_payload = minted_initial("remote-merge-applied-replay-mint.db");
        store
            .remote()
            .page()
            .write(&documents_merge_effect_pull(
                "srv1",
                vec![remote_effect(
                    "remote:initial",
                    "cursor-1",
                    &initial_payload,
                )],
            ))
            .unwrap();
        let pending = storage::testkit::intent_apply(
            &store,
            &storage::MergeRepositoryIntent {
                effect_id: "edit:effect".to_owned(),
                actor_id: "00000000000000000000000000000001".to_owned(),
                table: "documents".to_owned(),
                row_id: local_id.clone(),
                field: "body".to_owned(),
                kind: storage::MergeFieldKind::Text,
                intent: storage::MergeRepositoryIntentKind::Operation(
                    storage::MergeOperation::Plan {
 plan: r#"{"commands":[{"type":"textInsert","slot":0,"target":{"type":"root"},"anchor":{"type":"end"},"text":"!"}],"result":{"type":"null"}}"#.to_owned(),
 group: None,
 },
                ),
                created_time: 2,
            },
        )
        .unwrap()
        .expect("the splice authors a pending effect");
        let mut envelope: serde_json::Value = serde_json::from_str(&merge_row_envelope_json(
            "edit",
            1,
            &local_id,
            &pending.hash,
        ))
        .unwrap();
        envelope["merge"][0]["intent"] = pending.intent.clone().unwrap();
        envelope["merge"][0]["actorId"] = pending.actor_id.clone().unwrap().into();
        envelope["merge"][0]["epoch"] = pending.epoch.into();
        storage::testkit::envelope_write(&store, "edit", 1, &envelope.to_string(), 1).unwrap();
        store
            .remote()
            .page()
            .write(&documents_merge_effect_pull(
                "srv1",
                vec![remote_effect("edit:effect", "cursor-2", &pending.payload)],
            ))
            .unwrap();

        let mut driver = test_driver(Arc::clone(&store), transport);
        driver.session.connected = true;
        driver.dispatch().await.unwrap();
        let prepared = &driver.pushes.inflight[0].envelope;
        let row_id = prepared.merge[0].row_id.clone();
        let effect_id = prepared.merge[0].effect_id.clone();
        let request_id = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent
            .iter()
            .find_map(|message| match message {
                ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                _ => None,
            })
            .expect("dispatch emits one mutation frame");
        trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .events
            .extend(covering_mutation_events(
                request_id,
                applied_push_result_with_merge(
                    "edit",
                    &row_id,
                    &effect_id,
                    "cursor-2",
                    &prepared.merge[0].hash,
                ),
            ));

        driver.receive_once(Duration::ZERO).await.unwrap();
        driver.receive_once(Duration::ZERO).await.unwrap();

        assert_eq!(
            store.remote().envelope().list(10).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            store
                .merge()
                .manifest()
                .read(&storage::FieldAt::new("documents", &local_id, "body"))
                .unwrap()
                .and_then(|manifest| manifest.accepted_cursor),
            Some("cursor-2".to_owned()),
            "settling after a pull is an exact no-op"
        );
    });
}
