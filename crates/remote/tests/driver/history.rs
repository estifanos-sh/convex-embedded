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
            checkpoint_manifest("srv1", "checkpoint-a", &a, None),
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
/// component tables were wiped, where the page still names a checkpoint whose history no longer
/// exists, so the checkpoint read comes back stale and the page opened again names the very same
/// checkpoint — must be reported once and then held, not re-attempted on every pull turn: an
/// unbounded loop of `embedded:pull` reads that never converges.
#[test]
fn an_unsatisfiable_page_history_is_reported_once_and_not_re_attempted() {
    let checkpoint = [1u8, 2, 3];
    let stale = || Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap();
    let mut model = documents_model(&["srv1"]);
    model.merge.insert(
        "srv1".to_owned(),
        VecDeque::from([checkpoint_manifest(
            "srv1",
            "checkpoint-wiped",
            &checkpoint,
            None,
        )]),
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

/// History that goes stale under every restart, because the manifest moves on each time the page
/// opens, is bounded like one that never moves: the entry restarts a fixed number of times, then
/// is held and reported once.
#[test]
fn a_manifest_that_moves_under_every_restart_is_held_after_its_restarts() {
    let restarts = remote::driver::testkit::STALE_RESTARTS;
    let checkpoint = [1u8, 2, 3];
    let mut model = documents_model(&["srv1"]);
    model.merge.insert(
        "srv1".to_owned(),
        (0..=restarts + 1)
            .map(|index| {
                checkpoint_manifest("srv1", &format!("checkpoint-{index}"), &checkpoint, None)
            })
            .collect(),
    );
    model.history = (0..=restarts + 1)
        .map(|_| Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap())
        .collect();
    let mut device = Device::with_schema(
        "remote-moving-stale-manifest.db",
        documents_merge_schema(),
        model,
    );

    let tick = device.watch(prefetch_descriptor());

    assert_eq!(refused(&tick).len(), 1);
    assert_eq!(device.driver().read_pending().unwrap().refused, 1);
    let model = device.model();
    assert_eq!(model.counters.history_reads, restarts + 1);
    assert_eq!(model.counters.opens, restarts + 1);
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

/// A page's merge history was fetched one field at a time, so a fresh replica's first pull cost
/// one hosted round trip per field in series — 40 fields at the observed ~0.78s each is longer
/// than every budget in play, and no tick ever arrived. The window keeps at most
/// `MAX_CONCURRENT_HISTORY_REQUESTS` requests outstanding and refills as each one lands, so the
/// same page costs that many waves instead. The cap is the load contract the hosted deployment
/// is owed, and it must hold across a field that pages more than once and across the abort a
/// failing field forces.
#[test]
fn eight_concurrent_history_requests_stay_capped() {
    crate::task::block_on(async move {
        // `wait_for_query_result_with_tick` loops to its deadline when no result is queued, so a
        // starved request fails this test by a 30s hang rather than by assertion. The schedule is
        // exact: eight requests open, then one refill per landed page, continuations first.
        let mut query_results = (0..41).map(|_| causal_page(None, true)).collect::<Vec<_>>();
        query_results[3] = causal_page(Some("continue-3"), false);
        query_results[21] = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": "not a boolean",
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-window-cap.db",
            VecDeque::from(query_results),
        );

        let Err(error) = prefetch(&mut driver, 40).await else {
            panic!("the malformed history page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failing field's decode error propagates: {error}",
        );

        assert!(
            !driver.subscriptions.history.window_trace.is_empty(),
            "the window ran at least one refill round",
        );
        for (window, queued) in &driver.subscriptions.history.window_trace {
            assert!(
                *window <= remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS,
                "the window never exceeds its cap: {window} outstanding",
            );
            assert_eq!(
                *window,
                (window + queued).min(remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS),
                "the window refills to the cap while any field is still queued",
            );
        }
        assert_eq!(
            driver
                .subscriptions
                .history
                .window_trace
                .iter()
                .map(|(window, _)| *window)
                .max(),
            Some(remote::driver::testkit::MAX_CONCURRENT_HISTORY_REQUESTS),
            "the window reached its cap rather than merely staying under it",
        );
        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(
            added, 29,
            "eight requests opened the page and one refilled behind each of the 21 pages that \
         landed before the failing one was harvested",
        );
        assert_eq!(
            added, removed,
            "the 22 harvested requests and the 7 the abort retired balance the window to zero",
        );
        assert!(
            driver.subscriptions.history.inflight.is_empty(),
            "the abort retired the whole window",
        );
    });
}

/// The window is driver-owned so that every exit path retires it. A field that fails mid-window
/// leaves seven hosted subscriptions open; leaking them would keep the deployment computing
/// results nothing will ever read, and would leave the driver's next page counting against a
/// window it cannot see.
#[test]
fn a_prefetch_error_unsubscribes_every_outstanding_request() {
    crate::task::block_on(async move {
        let mut query_results = (0..8).map(|_| causal_page(None, true)).collect::<Vec<_>>();
        query_results[2] = Value::try_from(serde_json::json!({
            "effects": [],
            "continueCursor": null,
            "isDone": "not a boolean",
        }))
        .unwrap();
        let (mut driver, trace) = prefetch_driver(
            "remote-prefetch-error-drains.db",
            VecDeque::from(query_results),
        );

        let Err(error) = prefetch(&mut driver, 8).await else {
            panic!("the third field's malformed page must abort the page");
        };
        assert!(
            matches!(error, RemoteError::Protocol(_)),
            "the failure propagates once, as itself: {error}",
        );

        let (added, removed) = query_set_modifications(&trace);
        assert_eq!(added, 8, "the whole page opened one request per field");
        assert_eq!(
            removed, 8,
            "five outstanding requests were retired alongside the three that landed",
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
    model.history[3] = Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap();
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
            query_results: (0..2).map(|_| causal_page(None, true)).collect(),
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
                function: "documents:read",
                args: &serde_json::json!({}),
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
                "bytes": serde_json::Value::from(Value::Bytes(vec![*byte])),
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
            accepted_matches_latest: false,
            checkpoint: Some(serde_json::from_value(manifest.clone()).unwrap()),
            cursor: None,
            bytes: Vec::new(),
            chunk_count: 0,
            ordinal: 0,
            effects: Vec::new(),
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
            let page = Value::try_from(serde_json::json!({
                "checkpoint": manifest,
                "chunks": group,
                "effects": [],
                "continueCursor": cursor,
                "isDone": index == last,
            }))
            .unwrap();
            outcome = remote::driver::history::apply_merge_history_page(
                &mut fetch,
                None,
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

/// A replica installs a hosted checkpoint only up to the compaction maximum the deployment folds
/// to: one byte past it is refused, and any checkpoint within it is planned.
#[test]
fn a_checkpoint_past_the_compaction_maximum_is_refused_and_any_other_is_planned() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let bytes =
            storage::WIRE_CHECKPOINT_MAX_BYTES - 2 + tc.draw(gs::integers::<usize>().max_value(4));
        let merge = remote::pull::PullMerge {
            table: "documents".to_owned(),
            id: "srv1".to_owned(),
            field: "body".to_owned(),
            kind: storage::MergeFieldKind::Text,
            lineage: canonical("srv1"),
            lazy: false,
            checkpoint: Some(
                serde_json::from_value(serde_json::json!({
                    "id": "checkpoint",
                    "throughCursor": "cursor-1",
                    "bytes": bytes,
                    "hash": remote::codec::sha256_hex(b"checkpoint"),
                }))
                .unwrap(),
            ),
            latest_cursor: Some("cursor-1".to_owned()),
            recent: None,
        };
        let planned = remote::driver::history::plan(&merge, None);
        assert_eq!(
            planned.is_err(),
            bytes > storage::WIRE_CHECKPOINT_MAX_BYTES,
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
        let row: serde_json::Value =
            serde_json::from_str(head.server_row.as_deref().expect("the row was adopted")).unwrap();
        let title = row["title"].as_str().unwrap().to_owned();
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
        let checkpoint: remote::pull::PullCheckpoint = serde_json::from_value(serde_json::json!({
            "id": "image",
            "throughCursor": "cursor-9",
            "bytes": image.len(),
            "hash": remote::codec::sha256_hex(&image),
        }))
        .unwrap();
        let payload = minted_initial("remote-stale-causal-floor-mint.db");
        let mut fetch = remote::driver::history::MergeFetch {
            accepted_matches_latest: false,
            checkpoint: None,
            cursor: Some("cursor-1".to_owned()),
            bytes: Vec::new(),
            chunk_count: 0,
            ordinal: 0,
            effects: Vec::new(),
        };
        let offer = offered.then_some(&checkpoint);
        for page in 0..earlier {
            let effect = remote_effect(
                &format!("remote:earlier:{page}"),
                &format!("cursor-{}", page + 2),
                &payload,
            );
            let value = Value::try_from(serde_json::json!({
                "effects": [{
                    "effectId": effect.effect_id,
                    "cursor": effect.cursor,
                    "bytes": serde_json::Value::from(Value::Bytes(effect.payload)),
                    "hash": effect.hash,
                }],
                "continueCursor": format!("cursor-{}", page + 2),
                "isDone": false,
            }))
            .unwrap();
            let paged = remote::driver::history::apply_merge_history_page(
                &mut fetch,
                offer.filter(|_| false),
                FunctionResult::Value(value),
            );
            assert!(matches!(paged, Ok(false)), "{paged:?}");
        }
        let stale = Value::try_from(serde_json::json!({ "kind": "stale" })).unwrap();
        let outcome = remote::driver::history::apply_merge_history_page(
            &mut fetch,
            offer,
            FunctionResult::Value(stale),
        );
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
