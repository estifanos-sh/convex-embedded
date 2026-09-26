//! A foreground wait (a query, a mutation, a close's progress) that loses its connection retries
//! it at the reconnect pace instead of waiting out its operation deadline on a socket nobody
//! reopens.

use super::*;

use remote::RemoteClock as _;

/// A driver whose last reconnect failed, over a transport that refuses `failures` more connects,
/// and the simulated time a query wait spent before it was connected again.
fn reconnected_after(failures: usize) -> (bool, u64, usize) {
    crate::task::block_on(async move {
        let trace = Arc::new(Mutex::new(TransportTrace {
            connect_failures: failures,
            ..TransportTrace::default()
        }));
        let clock = StepClock::default();
        let mut config = test_config();
        config.timing.operation_timeout = Duration::from_secs(30);
        let mut driver = RemoteDriver::open(
            config,
            NativeStore::new(test_store(&format!("remote-reconnect-wait-{failures}.db"))),
            TraceTransport {
                trace: Arc::clone(&trace),
            },
            clock.clone(),
            remote::testkit::Unreachable,
        );
        driver.session.connected = false;
        let deadline = driver.session.operation_deadline();
        let started = clock.monotonic_ms();
        while !driver.session.connected && clock.monotonic_ms() < deadline {
            let timeout = driver.session.config.timing.receive_timeout;
            driver
                .session
                .receive_once_before(&mut driver.pushes, deadline, "query")
                .await
                .unwrap();
            clock.advance(u64::try_from(timeout.as_millis()).unwrap());
        }
        let connects = trace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .connects;
        (
            driver.session.connected,
            clock.monotonic_ms() - started,
            connects,
        )
    })
}

#[test]
fn a_wait_that_lost_its_connection_reconnects_before_its_deadline() {
    let (connected, elapsed, connects) = reconnected_after(0);
    assert!(
        connected,
        "the wait never reconnected: {connects} connects in {elapsed} ms"
    );
    assert!(elapsed <= 250, "reconnecting took {elapsed} ms");
    assert_eq!(connects, 1);

    let (connected, elapsed, connects) = reconnected_after(3);
    assert!(
        connected,
        "the wait never reconnected: {connects} connects in {elapsed} ms"
    );
    assert_eq!(
        connects, 4,
        "a refused connect is retried at the reconnect pace"
    );
    assert!(
        (750..=1_000).contains(&elapsed),
        "three refused connects at 250 ms each took {elapsed} ms"
    );
}

#[test]
fn a_push_whose_connect_is_refused_waits_for_the_reconnect_instead_of_ending_the_actor() {
    crate::task::block_on(async move {
        let store = test_store("remote-reconnect-dispatch.db");
        storage::testkit::envelope_write(
            &store,
            "queued",
            1,
            &replay_envelope_json("queued", 1),
            1,
        )
        .unwrap();
        let trace = Arc::new(Mutex::new(TransportTrace {
            connect_failures: 1,
            ..TransportTrace::default()
        }));
        let mut driver = test_driver(
            store,
            TraceTransport {
                trace: Arc::clone(&trace),
            },
        );
        driver.session.connected = false;

        let refused = driver.pushes.dispatch(&mut driver.session).await.unwrap();
        assert_eq!(refused.push_attempted, 0);
        assert!(!driver.session.connected);
        assert_eq!(sent_mutation_frames(&trace), 0);

        let dispatched = driver.pushes.dispatch(&mut driver.session).await.unwrap();
        assert_eq!(dispatched.push_attempted, 1);
        assert_eq!(sent_mutation_frames(&trace), 1);
    });
}
