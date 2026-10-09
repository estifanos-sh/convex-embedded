use hegel::generators as gs;

use super::deployment::*;
use super::*;

/// Once payload deletion has advanced a field's history past the checkpoint a page answer named,
/// resuming that checkpoint observes its tail is gone. The stale outcome discards only the partial
/// bytes and opens the page again, which names the history that holds now; the page lands from
/// it, is never held as refused, and nothing is reported.
#[test]
fn a_stale_checkpoint_restarts_from_the_page_s_current_history() {
    let a = [1u8, 2, 3, 4];
    let c = [5u8, 6, 7];
    let payload = minted_initial("remote-stale-checkpoint-restart-mint.db");
    let mut model = documents_model(&["srv1"]);
    model.merge.insert(
        "srv1".to_owned(),
        VecDeque::from([
            causal_manifest("srv1", "cursor-0"),
            causal_manifest("srv1", "cursor-1"),
        ]),
    );
    let mut pages = stale_checkpoint_pages(&a, &c);
    pages.pop_back();
    pages.push_back(effects_page(&[("remote:initial", "cursor-1", &payload)]));
    model.history = pages;
    let mut device = Device::with_schema(
        "remote-stale-checkpoint-restart.db",
        documents_merge_schema(),
        model,
    );

    let tick = device.watch(prefetch_descriptor());

    assert_eq!(
        tick.pull_diagnostics, 0,
        "a stale checkpoint is a restart signal"
    );
    assert_eq!(
        device.driver().read_pending().unwrap(),
        RemotePending::default()
    );
    let model = device.model();
    assert!(
        model.history.is_empty(),
        "the restart read the current history"
    );
    assert_eq!(
        (model.counters.opens, model.counters.closes),
        (2, 1),
        "the stale page is closed and opened again"
    );
    drop(model);
    let manifest = body_manifest(&device.driver().db(), "srv1");
    assert_eq!(manifest.accepted_cursor.as_deref(), Some("cursor-1"));
}

/// A page whose merge history the client can never reconcile — the production shape after the
/// component tables were wiped, where the page still names a cursor whose history no longer
/// exists, so the causal read comes back stale with no image to offer and the page opened again
/// names the very same cursor — must be reported once and then held, not re-attempted on every pull turn: an
/// unbounded loop of `embedded:pull` reads that never converges.
#[test]
fn an_unsatisfiable_page_history_is_reported_once_and_not_re_attempted() {
    let stale = || remote::sync::decode(serde_json::json!({ "kind": "stale" })).unwrap();
    let mut model = documents_model(&["srv1"]);
    model.merge.insert(
        "srv1".to_owned(),
        VecDeque::from([causal_manifest("srv1", "cursor-wiped")]),
    );
    model.history = VecDeque::from([stale(), stale()]);
    let mut device = Device::with_schema(
        "remote-unsatisfiable-manifest.db",
        documents_merge_schema(),
        model,
    );

    let first = device.watch(prefetch_descriptor());

    assert_eq!(
        (first.pull_diagnostics, refused(&first).len()),
        (0, 1),
        "the unsatisfiable history is refused on its query exactly once",
    );
    let reads = device.model().counters.history_reads;
    assert_eq!(
        reads, 2,
        "the history was genuinely attempted: a stale read, and one more against the page \
         opened again"
    );
    assert_eq!(
        device.driver().read_pending().unwrap(),
        RemotePending {
            refused: 1,
            ..RemotePending::default()
        },
        "a held page is reported as refused, not as scope the driver still owes",
    );

    let second = device.settle();
    assert!(
        second.refusals.is_empty(),
        "a held page is not re-attempted every turn",
    );
    assert_eq!(
        device.model().counters.history_reads,
        reads,
        "a held page puts no further history read on the wire",
    );
}

/// History that goes stale under each restart, because the manifest moves on each time the page
/// opens, restarts as often as it moves: each restart answers a newer manifest, never a counter,
/// and the page lands once the manifest holds still.
#[test]
fn a_manifest_that_moves_restarts_until_it_holds_still() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let moves = tc.draw(gs::integers::<usize>().min_value(1).max_value(12));
        let payload = minted_initial(&format!("remote-moving-manifest-mint-{moves}.db"));
        let mut model = documents_model(&["srv1"]);
        model.merge.insert(
            "srv1".to_owned(),
            (0..=moves)
                .map(|index| causal_manifest("srv1", &format!("cursor-{index}")))
                .collect(),
        );
        model.history = (0..moves)
            .map(|_| remote::sync::decode(serde_json::json!({ "kind": "stale" })).unwrap())
            .collect();
        model.history.push_back(effects_page(&[(
            "remote:initial",
            &format!("cursor-{moves}"),
            &payload,
        )]));
        let mut device = Device::with_schema(
            &format!("remote-moving-stale-manifest-{moves}.db"),
            documents_merge_schema(),
            model,
        );

        let tick = device.watch(prefetch_descriptor());

        assert!(refused(&tick).is_empty(), "moves={moves}: never held");
        assert_eq!(
            device.driver().read_pending().unwrap(),
            RemotePending::default()
        );
        let model = device.model();
        assert_eq!(model.counters.opens, moves + 1, "moves={moves}");
        assert!(model.history.is_empty(), "moves={moves}");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(12)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// An image that moves on while a replica pages it is answered `stale` with the field's newest
/// image, and the transfer starts again on that one at once: nothing paged of the old image is
/// kept, and the new one completes as any transfer does.
#[test]
fn an_image_that_moves_mid_transfer_switches_to_the_newest_one() {
    let manifest = |id: &str, bytes: &[u8]| {
        serde_json::json!({
            "id": id,
            "throughCursor": null,
            "bytes": bytes.len(),
            "hash": remote::codec::sha256_hex(bytes),
        })
    };
    let (a, c) = ([1u8, 2, 3, 4], [5u8, 6, 7]);
    let mut fetch = remote::driver::history::MergeFetch {
        checkpoint: Some(checkpoint(&manifest("checkpoint-a", &a))),
        cursor: None,
        bytes: Vec::new(),
        ordinal: 0,
        effects: Vec::new(),
        effect_ids: std::collections::BTreeSet::new(),
    };
    let first = checkpoint_page(
        "checkpoint-a",
        &a,
        None,
        &serde_json::json!([{
            "ordinal": 0,
            "bytes": { "$bytes": "AQI=" },
            "hash": remote::codec::sha256_hex(&a[..2]),
        }]),
        &serde_json::json!([]),
        Some("chunk:0"),
        false,
    );
    assert!(matches!(
        remote::driver::history::apply_checkpoint_page(&mut fetch, FunctionResult::Value(first)),
        Ok(false)
    ));
    let stale = remote::sync::decode(serde_json::json!({
        "kind": "stale",
        "checkpoint": manifest("checkpoint-c", &c),
    }))
    .unwrap();
    assert!(matches!(
        remote::driver::history::apply_checkpoint_page(&mut fetch, FunctionResult::Value(stale)),
        Ok(false)
    ));
    assert_eq!(
        fetch
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.id.as_str()),
        Some("checkpoint-c")
    );
    assert_eq!(
        (fetch.bytes.len(), fetch.ordinal, fetch.cursor.as_deref()),
        (0, 0, None)
    );
    let whole = checkpoint_page(
        "checkpoint-c",
        &c,
        None,
        &serde_json::json!([{
            "ordinal": 0,
            "bytes": { "$bytes": "BQYH" },
            "hash": remote::codec::sha256_hex(&c),
        }]),
        &serde_json::json!([]),
        None,
        true,
    );
    assert!(matches!(
        remote::driver::history::apply_checkpoint_page(&mut fetch, FunctionResult::Value(whole)),
        Ok(true)
    ));
    assert_eq!(fetch.bytes, c);
}

/// A replicated query that throws — its row deleted on the deployment while a device still holds
/// it — is refused by the page every time it re-runs. It is one refusal: reported once, held
/// through re-runs that still refuse, and released the moment the page returns rows again.
#[test]
fn a_refused_page_is_held_until_it_returns_rows() {
    let mut device = Device::new("remote-throwing-subscription.db", seeded(1, 1));
    device.hold(0, 1);
    let row = device.model().rows.keys().next().cloned().unwrap();

    device.model().access(0, false);
    let first = device.settle();
    assert_eq!(first.pull_diagnostics, 0);
    assert!(refused(&first)
        .iter()
        .any(|error| error.contains("not a member")));
    assert_eq!(device.driver().read_pending().unwrap().refused, 1);
    let page = device.page_of(0);
    assert!(
        device.held(&page).is_empty(),
        "a page that refuses claims no rows"
    );

    device
        .model()
        .write(&row, Some(Row::new(0, "still refused")));
    let reruns = device.model().counters.reruns;
    let rerun = device.settle();
    assert_eq!(device.model().counters.reruns, reruns + 1);
    assert!(
        rerun.refusals.is_empty(),
        "a re-run that still refuses is held, whatever it answers",
    );
    assert_eq!(device.driver().read_pending().unwrap().refused, 1);

    device.model().access(0, true);
    let released = device.settle();
    assert_eq!(
        released
            .refusals
            .iter()
            .map(|refusal| refusal.message.is_none())
            .collect::<Vec<_>>(),
        [true],
        "the refusal ends"
    );
    assert_eq!(
        device.driver().read_pending().unwrap().refused,
        0,
        "rows release the hold"
    );
    assert_eq!(device.held(&page).len(), 1);
}

/// Acceptance is never derived from the last wire message: a fresh driver holds none — the
/// reload shape — so every already converged field would re-pull its causal history to rediscover
/// what the local manifest already said. On a warm store that is the whole reconnect cost: one
/// serial hosted round trip per field, none of which can change anything. The local manifest read
/// settles it instead.
#[test]
fn a_converged_field_costs_no_round_trip_on_a_fresh_driver() {
    let name = "remote-converged-merge-fresh-driver.db";
    let store = converged_documents_store(name);
    let before = body_manifest(&store, "srv1");
    assert_eq!(before.accepted_cursor, Some("cursor-1".to_owned()));
    let mut model = documents_model(&["srv1"]);
    model.merge.insert(
        "srv1".to_owned(),
        VecDeque::from([causal_manifest("srv1", "cursor-1")]),
    );
    model.history = (0..4).map(|_| causal_page(None, true)).collect();
    let mut device = Device::on(
        storage::testkit::Scratch::path(name),
        documents_merge_schema(),
        model,
        store,
    );

    let tick = device.watch(prefetch_descriptor());

    assert_eq!(tick.pull_diagnostics, 0);
    assert_eq!(
        device.model().counters.history_reads,
        0,
        "a field the durable manifest already accepted costs no hosted round trip",
    );
    let page = device.page_of(0);
    assert_eq!(
        device.held(&page).keys().collect::<Vec<_>>(),
        ["srv1"],
        "the converged page still lands its membership"
    );
    assert_eq!(
        body_manifest(&device.driver().db(), "srv1"),
        before,
        "a converged field stages no merge change",
    );
}

/// A page's merge history is read in batches: the fields it is behind on go together, up to
/// `WIRE_HISTORY_FIELDS` a request, so a cold page of N fields costs ceil(N / B) history requests
/// whatever its size, at 1x and 10x the fields, and the window keeps at most
/// `MAX_CONCURRENT_HISTORY_REQUESTS` of them outstanding, refilling as each lands.
#[test]
fn a_page_s_history_costs_one_request_per_batch_of_fields_and_stays_capped() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let base = tc.draw(gs::integers::<usize>().min_value(1).max_value(16));
        for fields in [base, 10 * base] {
            crate::task::block_on(async move {
                let batch = storage::WIRE_HISTORY_FIELDS;
                let requests = fields.div_ceil(batch);
                let results = (0..requests)
                    .map(|request| causal_batch((fields - request * batch).min(batch)))
                    .collect::<VecDeque<_>>();
                let (mut driver, trace) =
                    prefetch_driver(&format!("remote-prefetch-batch-{fields}.db"), results);
                let prepared = prefetch(&mut driver, fields)
                    .await
                    .expect("every field's history lands");
                assert_eq!(prepared.len(), fields);
                let (added, removed) = query_set_modifications(&trace);
                assert_eq!(
                    added, requests,
                    "{fields} fields cost {requests} history requests"
                );
                assert_eq!(added, removed, "every request is retired once it lands");
                let cap = remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS;
                for (window, _) in &driver.subscriptions.history.window_trace {
                    assert!(*window <= cap, "the window never exceeds its cap: {window}");
                }
                assert_eq!(
                    driver
                        .subscriptions
                        .history
                        .window_trace
                        .iter()
                        .map(|(window, _)| *window)
                        .max(),
                    Some(requests.min(cap)),
                    "the window fills to its cap while requests are queued",
                );
            });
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

/// The window is driver-owned so that every exit path retires it. A field that fails mid-window
/// leaves seven hosted subscriptions open; leaking them would keep the deployment computing
/// results nothing will ever read, and would leave the driver's next page counting against a
/// window it cannot see.
#[test]
fn a_prefetch_error_unsubscribes_every_outstanding_request() {
    crate::task::block_on(async move {
        let batch = storage::WIRE_HISTORY_FIELDS;
        let mut query_results = (0..4).map(|_| causal_batch(batch)).collect::<Vec<_>>();
        query_results[2] = remote::sync::decode(serde_json::json!({
            "answers": (0..batch).map(|_| serde_json::json!({
                "effects": [],
                "continueCursor": null,
                "isDone": "not a boolean",
            })).collect::<Vec<_>>(),
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-error-drains.db",
            VecDeque::from(query_results),
        );

        let Err(error) = prefetch(&mut driver, 4 * batch).await else {
            panic!("the third batch's malformed page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failure propagates once, as itself: {error}",
        );

        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(
            added, 4,
            "the whole page opened one request per batch of fields"
        );
        assert_eq!(
            removed, 4,
            "the outstanding request was retired alongside the three that landed",
        );
        assert!(
            driver.subscriptions.history.inflight.is_empty(),
            "no subscriber id outlives the aborted window",
        );
    });
}

/// A page's history costs one round trip per field against a membership the app query recomputes
/// on each one, so a page of the newest N rows loses its Nth row to any concurrent insert —
/// including the puller's own. That row's causal read answers `stale`, and the page must restart
/// against the membership that now holds. A field with no checkpoint reaches the same restart as
/// a checkpoint does, through the same signal; without it one evicted row fails the whole pull
/// and strands every other row the page carried.
#[test]
fn a_stale_causal_field_restarts_from_the_current_membership() {
    let rows = ["srv0", "srv1", "srv2", "srv3"];
    let mut model = documents_model(&rows);
    model.bound = remote::page::PAGE_ROWS;
    for row in rows {
        model.merge.insert(
            row.to_owned(),
            VecDeque::from([causal_manifest(row, &format!("cursor-{row}"))]),
        );
    }
    model.history = (0..4).map(|_| causal_page(None, true)).collect();
    model.history[3] = remote::sync::decode(serde_json::json!({ "kind": "stale" })).unwrap();
    model
        .history
        .extend((0..3).map(|_| causal_page(None, true)));
    model.evict = vec!["srv3".to_owned()];
    let mut device = Device::with_schema(
        "remote-stale-causal-restart.db",
        documents_merge_schema(),
        model,
    );

    let tick = device.watch(prefetch_descriptor());

    assert_eq!(
        tick.pull_diagnostics, 0,
        "an evicted row is a restart signal, not a pull failure"
    );
    let page = device.page_of(0);
    assert_eq!(
        device.held(&page).keys().collect::<Vec<_>>(),
        ["srv0", "srv1", "srv2"],
        "the restart adopts the membership that holds now"
    );
    assert!(
        device.model().history.is_empty(),
        "every field of the page opened again resolved after the restart",
    );
}

/// The turn that waits for a page's merge history is pumping the same socket every mutation
/// response arrives on, so a durable replay can settle inside that wait. The settlement is
/// committed before the wait returns and its tick is the only carrier for the verdict the
/// application is waiting on, the tables it changed, and the counters it produced — and the
/// prefetch loop has no tick of its own to return it on. Dropping it loses all of that
/// permanently, because nothing re-derives a settlement that already committed.
#[test]
fn a_settlement_taken_while_the_prefetch_window_waits_is_carried_to_the_next_tick() {
    crate::task::block_on(async move {
        let store = documents_merge_store("remote-carried-settlement.db");
        storage::testkit::envelope_write(
            &store,
            "settled",
            1,
            &replay_envelope_json("settled", 1),
            1,
        )
        .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            auto_respond_to_mutations: true,
            mutation_settlements: VecDeque::from([applied_push_result("settled")]),
            query_results: VecDeque::from([causal_batch(2)]),
            state_version: Some(StateVersion::initial()),
            ..TransportTrace::default()
        }));
        let transport = TraceTransport {
            trace: Arc::clone(&trace),
        };
        let mut driver = test_driver(store, transport);
        driver.session.connected = true;
        let pushed = driver.ready(false, || false).await.unwrap();
        assert_eq!(pushed.push_attempted, 1, "the replay is inflight");
        assert_eq!(
            pushed.push_accepted, 0,
            "its response has not been read yet",
        );

        prefetch(&mut driver, 2)
            .await
            .expect("the page resolves every field");

        let mut tick = RemoteTick::default();
        driver.release_tick(&mut tick).unwrap();
        assert_eq!(
            tick.push_accepted, 1,
            "the settlement the window took off the socket is reported",
        );
        assert_eq!(
            tick.settlements.len(),
            1,
            "and the verdict the application waits on rides with it",
        );

        let mut again = RemoteTick::default();
        driver.release_tick(&mut again).unwrap();
        assert_eq!(again.push_accepted, 0, "carried work is reported once");
        assert!(again.settlements.is_empty(), "and its settlement once");
    });
}

/// Prepares the merge history of a page naming `fields` unconverged fields, through the window
/// every page's history is fetched in.
async fn prefetch(
    driver: &mut RemoteDriver,
    fields: usize,
) -> RemoteResult<Vec<remote::driver::history::PreparedMerge>> {
    let page = pull::PullPage::decode(documents_many_merge_result(fields)).unwrap();
    driver
        .subscriptions
        .history
        .prepare_page(
            &mut driver.session,
            &mut driver.pushes,
            remote::driver::history::Query {
                replica_id: "0123456789abcdef0123456789abcdef",
                epoch: 0,
                page_id: "page-0",
            },
            &page.merge,
        )
        .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hegel::PrettyPrintable)]
enum TransferFlaw {
    None,
    /// The manifest names one byte more than the chunks hold, under their true hash.
    ManifestLength,
    /// The manifest names the chunks' length under another hash.
    ManifestHash,
    /// A chunk arrives under the next chunk's ordinal, with its own hash.
    ChunkOrdinal,
    /// A chunk arrives under its ordinal with another chunk's hash.
    ChunkHash,
    /// An incomplete page after the first omits its continuation cursor.
    OmittedCursor,
    /// An incomplete page after the first repeats the cursor it resumed from.
    RepeatedCursor,
    /// The completing page still names a continuation cursor.
    FinalCursor,
}

/// One chunk per byte, the one at `flawed_chunk` carrying `flaw` when it is a chunk's.
fn transfer_chunks(
    bytes: &[u8],
    flaw: TransferFlaw,
    flawed_chunk: usize,
) -> Vec<serde_json::Value> {
    bytes
        .iter()
        .enumerate()
        .map(|(ordinal, byte)| {
            let wrong = ordinal == flawed_chunk;
            serde_json::json!({
                "ordinal": ordinal + usize::from(wrong && flaw == TransferFlaw::ChunkOrdinal),
                "bytes": remote::sync::json(&Value::Bytes(vec![*byte])),
                "hash": if wrong && flaw == TransferFlaw::ChunkHash {
                    remote::codec::sha256_hex(&[byte.wrapping_add(1)])
                } else {
                    remote::codec::sha256_hex(&[*byte])
                },
            })
        })
        .collect()
}

/// A checkpoint transfer assembles exactly the manifest's bytes: it completes on its last page
/// only when every chunk arrives in order under its own hash, every incomplete page names a new
/// continuation cursor and the last names none, and the assembled bytes have the manifest's
/// length and hash. Any one flaw is refused before the transfer completes.
#[test]
fn a_checkpoint_transfer_completes_exactly_when_every_page_and_chunk_is_whole() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let bytes = tc.draw(gs::vecs(gs::integers::<u8>()).min_size(3).max_size(10));
        let pages = tc.draw(gs::integers::<usize>().min_value(3).max_value(bytes.len()));
        let flaw = tc.draw(gs::sampled_from(vec![
            TransferFlaw::None,
            TransferFlaw::ManifestLength,
            TransferFlaw::ManifestHash,
            TransferFlaw::ChunkOrdinal,
            TransferFlaw::ChunkHash,
            TransferFlaw::OmittedCursor,
            TransferFlaw::RepeatedCursor,
            TransferFlaw::FinalCursor,
        ]));
        let flawed_chunk = tc.draw(gs::integers::<usize>().max_value(bytes.len() - 1));
        let flawed_page = tc.draw(gs::integers::<usize>().min_value(1).max_value(pages - 2));
        let manifest = serde_json::json!({
            "id": "checkpoint",
            "throughCursor": null,
            "bytes": bytes.len() + usize::from(flaw == TransferFlaw::ManifestLength),
            "hash": if flaw == TransferFlaw::ManifestHash {
                remote::codec::sha256_hex(b"another")
            } else {
                remote::codec::sha256_hex(&bytes)
            },
        });
        let chunks = transfer_chunks(&bytes, flaw, flawed_chunk);
        let groups = (0..pages)
            .map(|page| &chunks[page * chunks.len() / pages..(page + 1) * chunks.len() / pages])
            .collect::<Vec<_>>();
        let mut fetch = remote::driver::history::MergeFetch {
            checkpoint: Some(checkpoint(&manifest)),
            cursor: None,
            bytes: Vec::new(),
            ordinal: 0,
            effects: Vec::new(),
            effect_ids: std::collections::BTreeSet::new(),
        };
        let last = groups.len() - 1;
        let mut outcome = Ok(false);
        for (index, group) in groups.iter().enumerate() {
            let cursor = if index == last {
                (flaw == TransferFlaw::FinalCursor).then(|| "after".to_owned())
            } else if index == flawed_page && flaw == TransferFlaw::OmittedCursor {
                None
            } else if index == flawed_page && flaw == TransferFlaw::RepeatedCursor {
                Some(format!("cursor-{}", index - 1))
            } else {
                Some(format!("cursor-{index}"))
            };
            let page = remote::sync::decode(serde_json::json!({
                "checkpoint": manifest,
                "chunks": group,
                "effects": [],
                "continueCursor": cursor,
                "isDone": index == last,
            }))
            .unwrap();
            outcome = remote::driver::history::apply_checkpoint_page(
                &mut fetch,
                FunctionResult::Value(page),
            );
            match &outcome {
                Ok(false) => assert!(index < last, "only the last page completes"),
                Ok(true) => assert_eq!(index, last, "the transfer completes on its last page"),
                Err(_) => break,
            }
        }
        if flaw == TransferFlaw::None {
            assert!(matches!(outcome, Ok(true)), "a whole transfer completes");
            assert_eq!(fetch.bytes, bytes);
        } else {
            assert!(
                matches!(outcome, Err(RemoteError::Protocol(_))),
                "{flaw:?} is refused, not {outcome:?}"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A replica takes up a hosted state image of any size its causal answer offers: it is paged in
/// chunks, so nothing refuses it for its length.
#[test]
fn an_offered_image_of_any_size_is_taken_up() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let bytes = tc.draw(gs::integers::<usize>().max_value(1 << 40));
        let mut fetch = remote::driver::history::MergeFetch {
            checkpoint: None,
            cursor: Some("cursor-1".to_owned()),
            bytes: Vec::new(),
            ordinal: 0,
            effects: Vec::new(),
            effect_ids: std::collections::BTreeSet::new(),
        };
        let stale = remote::sync::decode(serde_json::json!({
            "kind": "stale",
            "checkpoint": {
                "id": "checkpoint",
                "throughCursor": "cursor-1",
                "bytes": bytes,
                "hash": remote::codec::sha256_hex(b"checkpoint"),
            },
        }))
        .unwrap();
        assert!(
            apply_causal(&mut fetch, stale).is_ok() && fetch.checkpoint.is_some(),
            "a checkpoint of {bytes} bytes"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(20)
            .derandomize(true)
            .database(None),
    )
    .run();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hegel::PrettyPrintable)]
enum HistoryFailure {
    /// An incomplete causal page with no continuation cursor.
    OmittedCursor,
    /// A complete causal page that still names a continuation cursor.
    FinalCursor,
}

/// A page whose re-run brings history the replica cannot take is held as failed: the entry is
/// refused on its query once, and no page of it is opened again while it stays in the scope,
/// whatever the deployment writes to its rows afterwards.
#[test]
fn a_page_whose_re_run_history_fails_is_held_and_never_opened_again() {
    let payload = minted_initial("remote-held-failed-mint.db");
    hegel::Hegel::new(move |tc: hegel::TestCase| {
        let failure = tc.draw(gs::sampled_from(vec![
            HistoryFailure::OmittedCursor,
            HistoryFailure::FinalCursor,
        ]));
        let writes = tc.draw(gs::integers::<usize>().max_value(3));
        let mut model = documents_model(&["srv1"]);
        model.merge.insert(
            "srv1".to_owned(),
            VecDeque::from([
                causal_manifest("srv1", "cursor-1"),
                causal_manifest("srv1", "cursor-2"),
            ]),
        );
        model.history = VecDeque::from([
            effects_page(&[("remote:initial", "cursor-1", &payload)]),
            match failure {
                HistoryFailure::OmittedCursor => causal_page(None, false),
                HistoryFailure::FinalCursor => causal_page(Some("cursor-3"), true),
            },
        ]);
        let mut device =
            Device::with_schema("remote-held-failed.db", documents_merge_schema(), model);
        let opened = device.watch(prefetch_descriptor());
        assert!(opened.refusals.is_empty(), "the first page lands");
        device.model().write("srv1", Some(Row::new(0, "1")));
        let mut refusals = device.settle().refusals.len();
        for write in 0..writes {
            device
                .model()
                .write("srv1", Some(Row::new(0, &format!("{}", write + 2))));
            refusals += device.settle().refusals.len();
        }
        assert_eq!(refusals, 1, "the failure is refused on its query once");
        assert_eq!(
            device.model().counters.opens,
            1,
            "a failed entry opens no page again"
        );
        assert_eq!(device.driver().read_pending().unwrap().refused, 1);
    })
    .settings(
        hegel::Settings::new()
            .test_cases(12)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A merge-only write reaches a watching device: the page's watch answers with the field's new
/// cursor, and a history read the socket lost on the way is read again on a later turn instead of
/// the answer being taken as done, so the device stages the new history whatever the read met.
#[test]
fn a_merge_only_write_reaches_a_watching_device() {
    let payload = minted_initial("remote-watched-merge-mint.db");
    hegel::Hegel::new(move |tc: hegel::TestCase| {
        let stalls = tc.draw(gs::integers::<usize>().max_value(2));
        let mut empty = causal_manifest("srv1", "cursor-1");
        empty.as_object_mut().unwrap().remove("latestCursor");
        let mut model = documents_model(&["srv1"]);
        model
            .merge
            .insert("srv1".to_owned(), VecDeque::from([empty]));
        let mut device =
            Device::watching_with("remote-watched-merge.db", documents_merge_schema(), model);
        device.watch(prefetch_descriptor());
        {
            let mut model = device.model();
            model.merge.insert(
                "srv1".to_owned(),
                VecDeque::from([causal_manifest("srv1", "cursor-1")]),
            );
            model.history =
                VecDeque::from([effects_page(&[("remote:initial", "cursor-1", &payload)])]);
            model.stalls = stalls;
            model.publish();
        }
        device.settle();
        assert!(
            device.model().history.is_empty(),
            "the device read the field's new history"
        );
        assert_eq!(
            body_manifest(&device.driver().db(), "srv1")
                .accepted_cursor
                .as_deref(),
            Some("cursor-1"),
            "the merge-only write is staged",
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(6)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// Law (Snapshot): a row is replaced only by a version read at a later snapshot, so a page's
/// rows carry the snapshot they were read at. A turn that prepares a page's merge history reads
/// the socket meanwhile, and a transition it takes there can move the page past what was read: a
/// stamp taken then would let an older page displace a settlement that committed in between.
/// Over a watching device and one that takes its pages up from its inbox, a rename the page
/// carries beside a merge write, a rename that commits while its history is read, and history
/// reads the socket loses, the row the device holds carries no clock later than the newest
/// snapshot at which the deployment still answered it as held.
#[test]
fn a_page_s_rows_carry_the_snapshot_they_were_read_at() {
    let payload = minted_initial("remote-snapshot-mint.db");
    hegel::Hegel::new(move |tc: hegel::TestCase| {
        let watch = tc.draw(gs::booleans());
        let stalls = tc.draw(gs::integers::<usize>().max_value(2));
        let rename = tc.draw(gs::booleans());
        let concurrent = tc.draw(gs::booleans());
        let mut empty = causal_manifest("srv1", "cursor-1");
        empty.as_object_mut().unwrap().remove("latestCursor");
        let mut model = documents_model(&["srv1"]);
        model
            .merge
            .insert("srv1".to_owned(), VecDeque::from([empty]));
        let name = format!("remote-snapshot-{}.db", tc.draw(gs::integers::<u32>()));
        let mut device = if watch {
            Device::watching_with(&name, documents_merge_schema(), model)
        } else {
            Device::with_schema(&name, documents_merge_schema(), model)
        };
        device.watch(prefetch_descriptor());
        {
            let mut model = device.model();
            model.merge.insert(
                "srv1".to_owned(),
                VecDeque::from([causal_manifest("srv1", "cursor-1")]),
            );
            model.history =
                VecDeque::from([effects_page(&[("remote:initial", "cursor-1", &payload)])]);
            model.stalls = stalls;
            if concurrent {
                model.concurrent = Some(("srv1".to_owned(), deployment::Row::new(0, "raced")));
            }
            if rename {
                model.write("srv1", Some(deployment::Row::new(0, "renamed")));
            } else {
                model.publish();
            }
        }
        device.settle();
        let head = device
            .driver()
            .db()
            .remote()
            .projection()
            .read("documents", "srv1")
            .unwrap()
            .expect("the device holds the row");
        let row = head.server_row.expect("the row was adopted");
        let title = row
            .get("title")
            .and_then(storage::Value::as_str)
            .unwrap()
            .to_owned();
        let read_at = device
            .model()
            .read_at
            .get(&("srv1".to_owned(), title.clone()))
            .copied()
            .expect("the deployment answered the row the device holds");
        assert!(
            head.logical_clock <= read_at,
            "{title} carries {} but was last answered at {read_at}",
            head.logical_clock,
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(24)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// Collection takes a field's log below its state image's cut, so a causal read from below that
/// floor answers `stale`. A replica holding the field (its cursor names where it stopped, however
/// many pages it has paged since) installs the image the deployment offers instead, as one too far
/// behind does, and its page lands from it; with no image offered the read is a stale restart.
#[test]
fn a_causal_read_below_the_collected_floor_installs_the_offered_image() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let earlier = tc.draw(gs::integers::<usize>().max_value(2));
        let offered = tc.draw(gs::booleans());
        let image = [3u8, 1, 4, 1, 5];
        let checkpoint_json = serde_json::json!({
            "id": "image",
            "throughCursor": "cursor-9",
            "bytes": image.len(),
            "hash": remote::codec::sha256_hex(&image),
        });
        let payload = minted_initial("remote-stale-causal-floor-mint.db");
        let mut fetch = remote::driver::history::MergeFetch {
            checkpoint: None,
            cursor: Some("cursor-1".to_owned()),
            bytes: Vec::new(),
            ordinal: 0,
            effects: Vec::new(),
            effect_ids: std::collections::BTreeSet::new(),
        };
        for page in 0..earlier {
            let effect = remote_effect(
                &format!("remote:earlier:{page}"),
                &format!("cursor-{}", page + 2),
                &payload,
            );
            let value = remote::sync::decode(serde_json::json!({
                "effects": [{
                    "effectId": effect.effect_id,
                    "cursor": effect.cursor,
                    "bytes": remote::sync::json(&Value::Bytes(effect.payload)),
                    "hash": effect.hash,
                }],
                "continueCursor": format!("cursor-{}", page + 2),
                "isDone": false,
            }))
            .unwrap();
            let paged = apply_causal(&mut fetch, value);
            assert!(matches!(paged, Ok(false)), "{paged:?}");
        }
        let stale = remote::sync::decode(if offered {
            serde_json::json!({ "kind": "stale", "checkpoint": checkpoint_json })
        } else {
            serde_json::json!({ "kind": "stale" })
        })
        .unwrap();
        let outcome = apply_causal(&mut fetch, stale);
        if !offered {
            assert!(
                matches!(outcome, Err(RemoteError::StaleCheckpoint)),
                "{outcome:?}"
            );
            return;
        }
        assert!(matches!(outcome, Ok(false)), "{outcome:?}");
        assert_eq!(
            fetch.checkpoint.as_ref().map(|fold| fold.id.as_str()),
            Some("image")
        );
        assert_eq!(
            fetch.cursor, None,
            "the image's transfer starts at its first chunk"
        );
        assert!(
            fetch.effects.is_empty(),
            "the effects paged below the floor are the image's"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(24)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// Law (Catch-up): a page names each collaborative field's newest commit, and nothing else of its
/// history. A device whose field stands behind that commit reads the log from the cursor it
/// accepted through, however many pages the tail takes, and converges: it accepts through the
/// newest commit, holds every group, and a page naming the same commit again reads nothing.
#[test]
fn a_device_behind_a_field_s_newest_commit_catches_up_and_converges() {
    let groups = minted_chain("remote-catch-up-mint.db", 12);
    hegel::Hegel::new(move |tc: hegel::TestCase| {
        let total = tc.draw(gs::integers::<usize>().min_value(1).max_value(groups.len()));
        let held = tc.draw(gs::integers::<usize>().max_value(total - 1));
        let page = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
        let cursor = |index: usize| format!("cursor-{index:02}");
        let log = groups[..total]
            .iter()
            .enumerate()
            .map(|(index, payload)| {
                let effect = remote_effect(&format!("remote:{index}"), &cursor(index + 1), payload);
                serde_json::json!({
                    "effectId": effect.effect_id,
                    "cursor": effect.cursor,
                    "bytes": remote::sync::json(&Value::Bytes(effect.payload)),
                    "hash": effect.hash,
                })
            })
            .collect::<Vec<_>>();
        let manifest = |through: usize| {
            let mut manifest = causal_manifest("srv1", &cursor(through));
            if through == 0 {
                manifest.as_object_mut().unwrap().remove("latestCursor");
            }
            manifest
        };
        let mut model = documents_model(&["srv1"]);
        model
            .merge
            .insert("srv1".to_owned(), VecDeque::from([manifest(held)]));
        model.log = log[..held].to_vec();
        model.log_page = page;
        let mut device =
            Device::watching_with("remote-catch-up.db", documents_merge_schema(), model);
        device.watch(prefetch_descriptor());
        {
            let mut model = device.model();
            model.asked.clear();
            model.log = log;
            model
                .merge
                .insert("srv1".to_owned(), VecDeque::from([manifest(total)]));
            model.publish();
        }
        device.settle();
        let accepted = body_manifest(&device.driver().db(), "srv1");
        assert_eq!(accepted.accepted_cursor, Some(cursor(total)));
        assert_eq!(
            device.model().asked.first().cloned().flatten(),
            (held > 0).then(|| cursor(held)),
            "the tail is read from the cursor the device accepted through"
        );
        assert_eq!(
            device.model().asked.len(),
            (total - held).div_ceil(page),
            "every page of the tail is read once"
        );
        let docs = storage::testkit::parse_docs(
            &device
                .driver()
                .db()
                .doc()
                .page()
                .read(&storage::ReadSpec {
                    table: "documents".to_owned(),
                    ..storage::ReadSpec::default()
                })
                .unwrap(),
        );
        assert_eq!(docs[0]["body"], serde_json::json!("hi".repeat(total)));
        let reads = device.model().counters.history_reads;
        device.model().publish();
        device.settle();
        assert_eq!(
            device.model().counters.history_reads,
            reads,
            "a converged field reads nothing"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(24)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// The image a manifest the deployment would send names.
fn checkpoint(manifest: &serde_json::Value) -> remote::pull::PullCheckpoint {
    remote::pull::PullCheckpoint {
        id: manifest["id"].as_str().unwrap().to_owned(),
        through_cursor: manifest["throughCursor"].as_str().map(str::to_owned),
        bytes: usize::try_from(manifest["bytes"].as_u64().unwrap()).unwrap(),
        hash: manifest["hash"].as_str().unwrap().to_owned(),
    }
}
