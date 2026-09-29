//! What the device refuses to take from a settlement or to send in a replay: an answer that
//! cannot belong to the envelope it settles, or a witness the envelope cannot vouch for, is a
//! protocol error that settles nothing and leaves the envelope queued, while every well-formed
//! one settles as drawn. Each property draws the shape and then at most one flaw, and checks
//! the device against that model.

use hegel::generators as gs;

use super::*;

/// A table's local id: `t|` and 32 hex digits.
fn local(ordinal: usize) -> String {
    format!("t|{ordinal:032x}")
}

fn hosted(ordinal: usize) -> String {
    format!("h{ordinal:031x}")
}

fn envelope(
    mutation_id: &str,
    commit_seq: i64,
    change: impl FnOnce(&mut serde_json::Value),
) -> String {
    let mut envelope: serde_json::Value =
        serde_json::from_str(&replay_envelope_json(mutation_id, commit_seq)).unwrap();
    change(&mut envelope);
    envelope.to_string()
}

fn settlement(fields: &serde_json::Value) -> FunctionResult {
    let mut settlement = serde_json::json!({
        "inserts": [],
        "schedules": [],
        "uploads": [],
        "revisions": [],
        "merge": [],
        "authoritative": [],
    });
    for (key, value) in fields.as_object().unwrap() {
        settlement[key] = value.clone();
    }
    FunctionResult::Value(Value::try_from(settlement).unwrap())
}

/// Hands `result` to the push lane as the answer to the queued `envelope`, and reports whether it
/// settled; a refusal must be the protocol's and leave the envelope queued.
fn complete(
    store: &Arc<storage::EmbeddedStore>,
    driver: &mut RemoteDriver,
    envelope: &str,
    result: &FunctionResult,
) -> bool {
    let decoded = PushEnvelope::decode(envelope).unwrap();
    let mutation_id = decoded.mutation_id.clone();
    let settled = driver.pushes.complete(
        &driver.session,
        Arc::new(decoded),
        result,
        RemoteTick::default(),
        0,
        None,
    );
    let queued = store
        .remote()
        .envelope()
        .list(8)
        .unwrap()
        .iter()
        .any(|queued| PushEnvelope::decode(queued).unwrap().mutation_id == mutation_id);
    match settled {
        Ok(_) => {
            assert!(!queued, "a settled envelope leaves the queue");
            true
        }
        Err(error) => {
            assert!(
                matches!(error, RemoteError::Protocol(_)),
                "a malformed settlement is the protocol's refusal, not {error:?}"
            );
            assert!(queued, "a refused settlement leaves its envelope queued");
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hegel::PrettyPrintable)]
enum InsertFlaw {
    None,
    /// The envelope allocated no local id for an insert.
    EmptyAllocation,
    /// The envelope allocated one local id to two inserts.
    RepeatedAllocation,
    /// The settlement answers an insert in another table than the envelope declared.
    OtherTable,
    /// The settlement answers an insert with no hosted id.
    EmptyId,
}

/// An applied settlement binds each insert's local id to its hosted id exactly when the envelope
/// allocated distinct local ids and the settlement answers every insert in its declared table
/// with a hosted id.
#[test]
fn an_applied_settlement_binds_inserts_only_when_both_sides_are_well_formed() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let count = tc.draw(gs::integers::<usize>().min_value(2).max_value(4));
        let flaw = tc.draw(gs::sampled_from(vec![
            InsertFlaw::None,
            InsertFlaw::EmptyAllocation,
            InsertFlaw::RepeatedAllocation,
            InsertFlaw::OtherTable,
            InsertFlaw::EmptyId,
        ]));
        let at = tc.draw(gs::integers::<usize>().min_value(1).max_value(count - 1));
        let mut allocations = (0..count).map(local).collect::<Vec<_>>();
        match flaw {
            InsertFlaw::EmptyAllocation => allocations[at] = String::new(),
            InsertFlaw::RepeatedAllocation => allocations[at] = allocations[at - 1].clone(),
            _ => {}
        }
        let text = envelope("insert", 1, |envelope| {
            envelope["localInserts"] = serde_json::json!(allocations);
            envelope["inserts"] = (0..count)
                .map(|ordinal| serde_json::json!({ "mutationId": "insert", "ordinal": ordinal, "table": "t" }))
                .collect();
        });
        let inserts = (0..count)
            .map(|ordinal| {
                let table = if flaw == InsertFlaw::OtherTable && ordinal == at { "issues" } else { "t" };
                let id = if flaw == InsertFlaw::EmptyId && ordinal == at { String::new() } else { hosted(ordinal) };
                serde_json::json!({ "ordinal": ordinal, "table": table, "id": id })
            })
            .collect::<Vec<_>>();
        let store = test_store("malformed-inserts.db");
        storage::testkit::envelope_write(&store, "insert", 1, &text, 1).unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
        let result = settlement(&serde_json::json!({
            "mutationId": "insert",
            "outcome": "applied",
            "result": null,
            "inserts": inserts,
        }));
        assert_eq!(complete(&store, &mut driver, &text, &result), flaw == InsertFlaw::None);
        if flaw == InsertFlaw::None {
            for (ordinal, allocation) in allocations.iter().enumerate() {
                let mapping = store.id().read("t", allocation).unwrap().unwrap();
                assert_eq!(mapping.convex_id(), Some(hosted(ordinal).as_str()));
            }
        }
    })
    .settings(hegel::Settings::new().test_cases(40).derandomize(true).database(None))
    .run();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hegel::PrettyPrintable)]
enum ReceiptFlaw {
    None,
    EmptyTable,
    EmptyRow,
    EmptyRev,
    RepeatedRev,
}

/// A rejected settlement retains a revision for each after-image it names only when every receipt
/// names a table, a row and a rev id of its own.
#[test]
fn a_rejected_settlement_retains_revisions_only_for_whole_receipts() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let count = tc.draw(gs::integers::<usize>().min_value(2).max_value(3));
        let flaw = tc.draw(gs::sampled_from(vec![
            ReceiptFlaw::None,
            ReceiptFlaw::EmptyTable,
            ReceiptFlaw::EmptyRow,
            ReceiptFlaw::EmptyRev,
            ReceiptFlaw::RepeatedRev,
        ]));
        let at = tc.draw(gs::integers::<usize>().min_value(1).max_value(count - 1));
        let store = test_store("malformed-receipts.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
        let seed = envelope("seed", 1, |envelope| {
            envelope["localInserts"] = (0..count).map(local).collect();
            envelope["inserts"] = (0..count)
                .map(|ordinal| serde_json::json!({ "mutationId": "seed", "ordinal": ordinal, "table": "t" }))
                .collect();
        });
        storage::testkit::envelope_write(&store, "seed", 1, &seed, 1).unwrap();
        let seeded = settlement(&serde_json::json!({
            "mutationId": "seed",
            "outcome": "applied",
            "result": null,
            "inserts": (0..count)
                .map(|ordinal| serde_json::json!({ "ordinal": ordinal, "table": "t", "id": hosted(ordinal) }))
                .collect::<Vec<_>>(),
        }));
        assert!(complete(&store, &mut driver, &seed, &seeded));

        let edit = envelope("edit", 2, |envelope| {
            envelope["afterImages"] = (0..count)
                .map(|ordinal| serde_json::json!({
                    "content": "value",
                    "table": "t",
                    "rowId": local(ordinal),
                    "value": { "n": ordinal },
                    "creationTime": 1,
                }))
                .collect();
        });
        storage::testkit::envelope_write(&store, "edit", 2, &edit, 2).unwrap();
        let receipts = (0..count)
            .map(|ordinal| {
                let flawed = ordinal == at;
                let table = if flawed && flaw == ReceiptFlaw::EmptyTable { String::new() } else { "t".to_owned() };
                let row = if flawed && flaw == ReceiptFlaw::EmptyRow { String::new() } else { hosted(ordinal) };
                let rev = match flaw {
                    ReceiptFlaw::EmptyRev if flawed => String::new(),
                    ReceiptFlaw::RepeatedRev if flawed => format!("rev-{}", ordinal - 1),
                    _ => format!("rev-{ordinal}"),
                };
                serde_json::json!({ "table": table, "rowId": row, "revId": rev })
            })
            .collect::<Vec<_>>();
        let rejected = settlement(&serde_json::json!({
            "mutationId": "edit",
            "outcome": "rejected",
            "error": { "code": "EMBEDDED_REJECTED" },
            "revisions": receipts,
        }));
        assert_eq!(complete(&store, &mut driver, &edit, &rejected), flaw == ReceiptFlaw::None);
    })
    .settings(hegel::Settings::new().test_cases(40).derandomize(true).database(None))
    .run();
}

/// An applied settlement acknowledges exactly the merge effects the envelope was prepared with,
/// and those are exactly the effects the queued envelope carries: an acknowledgement short or
/// over, or a prepared form that grew an effect, is refused before anything is written.
#[test]
fn an_applied_settlement_acknowledges_every_merge_effect_and_no_other() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let acknowledged = tc.draw(gs::integers::<usize>().max_value(2));
        let grown = tc.draw(gs::booleans());
        let store = test_store("malformed-merge.db");
        let queued = replay_envelope_json("edit", 1);
        storage::testkit::envelope_write(&store, "edit", 1, &queued, 1).unwrap();
        let row = local(0);
        let hash = remote::codec::sha256_hex(b"effect");
        let mut prepared: serde_json::Value =
            serde_json::from_str(&merge_row_envelope_json("edit", 1, &row, &hash)).unwrap();
        prepared["merge"][0]["payload"] = serde_json::Value::from(Value::Bytes(b"effect".to_vec()));
        let prepared = if grown { prepared.to_string() } else { queued };
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
        let ack = serde_json::json!({
            "effectId": "edit:effect",
            "table": "documents",
            "rowId": row,
            "field": "body",
            "kind": "text",
            "hash": hash,
            "cursor": "cursor-1",
        });
        let result = settlement(&serde_json::json!({
            "mutationId": "edit",
            "outcome": "applied",
            "result": null,
            "merge": vec![ack; acknowledged],
        }));
        assert_eq!(
            complete(&store, &mut driver, &prepared, &result),
            acknowledged == 0 && !grown
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(12)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A range witness is sent only when each of its members carries its hash: the prepared replay
/// then carries the digest of the pairs in place of whatever the queued one held, and a witness
/// whose member hashes run short or long is refused before anything is sent.
#[test]
fn a_range_witness_is_sent_only_when_every_member_has_its_hash() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let members = tc.draw(gs::integers::<usize>().max_value(3));
        let hashes = tc.draw(gs::integers::<usize>().max_value(3));
        let text = envelope("read", 1, |envelope| {
            envelope["reads"] = serde_json::json!([{
                "kind": "range",
                "table": "issues",
                "index": "by_status",
                "equality": [],
                "order": "asc",
                "membersHash": "queued",
                "members": (0..members).map(hosted).collect::<Vec<_>>(),
                "memberHashes": (0..hashes).map(|at| format!("hash-{at}")).collect::<Vec<_>>(),
            }]);
        });
        let store = test_store("malformed-range.db");
        storage::testkit::envelope_write(&store, "read", 1, &text, 1).unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let mut driver = test_driver(
            Arc::clone(&store),
            TraceTransport {
                trace: Arc::clone(&trace),
            },
        );
        driver.session.connected = true;
        let dispatched = crate::task::block_on(driver.dispatch());
        if members == hashes {
            dispatched.unwrap();
            assert_eq!(sent_mutation_frames(&trace), 1);
            let remote::push::BaseVersion::Range(range) =
                &driver.pushes.inflight[0].envelope.read_set[0]
            else {
                panic!("the witness stays a range");
            };
            assert_ne!(range.members_hash, "queued", "the digest is the members'");
        } else {
            assert!(matches!(dispatched, Err(RemoteError::Protocol(_))));
            assert_eq!(sent_mutation_frames(&trace), 0);
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(16)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A push whose response channel closed can never be answered: outside a discarded window that
/// is the protocol's failure, and inside one it is dropped with the rest of the window, while
/// the pushes behind it stay in flight.
#[test]
fn a_push_that_can_never_be_answered_fails_unless_its_window_is_discarded() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let discarding = tc.draw(gs::booleans());
        let behind = tc.draw(gs::integers::<usize>().max_value(2));
        let store = test_store("malformed-closed.db");
        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let mut driver = test_driver(Arc::clone(&store), TraceTransport { trace });
        let mut senders = Vec::new();
        for seq in 0..=behind {
            let id = format!("push-{seq}");
            let text = replay_envelope_json(&id, i64::try_from(seq).unwrap() + 1);
            storage::testkit::envelope_write(
                &store,
                &id,
                i64::try_from(seq).unwrap() + 1,
                &text,
                1,
            )
            .unwrap();
            let (send, result) = oneshot::channel();
            senders.push(send);
            driver.pushes.inflight.push_back(InflightPush {
                request_id: 0,
                envelope: PushEnvelope::decode(&text).unwrap().into(),
                direct: false,
                result,
                answered: None,
                sent_at: 0,
                consumed_seq: 0,
            });
        }
        drop(senders.remove(0));
        if discarding {
            driver.pushes.replay = ReplayLane::Discarding;
        }
        let settled = driver.settle();
        if discarding {
            settled.unwrap();
            assert_eq!(driver.pushes.inflight.len(), behind);
        } else {
            assert!(matches!(settled, Err(RemoteError::Protocol(_))));
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(8)
            .derandomize(true)
            .database(None),
    )
    .run();
}
