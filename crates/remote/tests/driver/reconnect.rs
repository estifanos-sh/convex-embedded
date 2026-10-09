//! A foreground wait (a query, a mutation, a close's progress) that loses its connection retries
//! it at the reconnect pace instead of waiting out its operation deadline on a socket nobody
//! reopens, and an idle actor retries it on the wakes it asks its host for, none of which a
//! host turn connecting meanwhile can swallow.

use super::deployment::*;
use super::*;

use hegel::generators as gs;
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

/// A page re-run while the socket is down leaves the page listed rather than ending the actor,
/// and the turn after the reconnect re-runs it.
#[test]
fn a_dirty_page_whose_re_run_connect_is_refused_waits_for_the_reconnect() {
    let mut device = Device::new("remote-reconnect-changed-result.db", seeded(1, 1));
    device.hold(0, 1);
    let page = device.page_of(0);
    let row = device.model().pages[&page].members[0].0.clone();
    device.model().write(&row, Some(Row::new(0, "renamed")));
    let driver = device.driver();
    crate::task::block_on(
        driver
            .session
            .receive_once(&mut driver.pushes, Duration::ZERO),
    )
    .unwrap();
    assert!(driver.rows.unobserved(&driver.session));

    driver.session.connected = false;
    device.model().connect_failures = 1;
    let reruns = device.model().counters.reruns;
    let refused = crate::task::block_on(device.driver().pull(|| false));
    assert!(
        refused.as_ref().err().is_none_or(RemoteError::is_transient),
        "a refused connect ended the actor: {:?}",
        refused.err()
    );
    let driver = device.driver();
    assert!(!driver.session.connected);
    assert!(
        driver.rows.unobserved(&driver.session),
        "the page stays listed"
    );
    assert_eq!(device.model().counters.reruns, reruns);

    device.settle();
    assert_eq!(device.model().counters.reruns, reruns + 1);
    assert_eq!(
        device.held(&page)[&row].title,
        "renamed",
        "the reconnected turn re-ran the listed page"
    );
}

/// A closing actor reports its progress only over the connection it still has: once the socket
/// is down it neither reconnects nor asks for a token, so an actor torn down with stale auth
/// cannot open a socket in its successor's name.
#[test]
fn a_closing_actor_never_reconnects_or_fetches_auth() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    crate::task::block_on(async move {
        for connected in [false, true] {
            let trace = Arc::new(Mutex::new(TransportTrace::default()));
            if connected {
                trace
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .events
                    .push_back(TransportEvent::Closed("deployment went away".to_owned()));
            }
            let asked = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&asked);
            let fetcher: remote::AuthTokenFetcher = Box::new(move |_force_refresh| {
                counted.fetch_add(1, Ordering::SeqCst);
                async {
                    Err(remote::RemoteError::Auth(
                        "auth request is stale".to_owned(),
                    ))
                }
                .boxed()
            });
            let mut driver = test_driver(
                test_store(&format!("remote-closing-no-reconnect-{connected}.db")),
                TraceTransport {
                    trace: Arc::clone(&trace),
                },
            );
            driver.session.config.auth = remote::config::RemoteAuth::Fetcher(Arc::new(fetcher));
            driver.session.connected = connected;

            driver.close().await.unwrap();

            let trace = trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(trace.connects, 0, "connected: {connected}");
            assert_eq!(asked.load(Ordering::SeqCst), 0, "connected: {connected}");
        }
    });
}

/// The network a [`Partitioned`] transport reaches the deployment over, and the host timers its
/// wakes wait on, in simulated time.
struct Network {
    clock: StepClock,
    host: HostIngress,
    reachable: bool,
    open: bool,
    connects: usize,
    /// How long each connect takes, drawn; a host timer that comes due meanwhile fires into the
    /// ingress while the connect is in flight, as a real socket's open races the wake timer.
    latency: u64,
    timers: Vec<u64>,
    /// What each connection that opened carried, in the order it was sent.
    log: Vec<Vec<ClientMessage>>,
}

impl Network {
    fn advance(&mut self, ms: u64) {
        self.clock.advance(ms);
        let now = self.clock.monotonic_ms();
        let due = self.timers.iter().filter(|at| **at <= now).count();
        self.timers.retain(|at| *at > now);
        for _ in 0..due {
            self.host.wake();
        }
    }

    fn down(&mut self) {
        self.reachable = false;
        if std::mem::take(&mut self.open) {
            self.host.closed("partitioned".to_owned());
        }
    }
}

/// The host transport over a Rust-owned ingress, as the binding's: a connect that succeeds
/// resets the ingress so nothing of the socket it replaces splices onto the new one.
struct Partitioned {
    network: Arc<Mutex<Network>>,
    signals: HostIngressReceiver,
}

impl Partitioned {
    fn network(&self) -> std::sync::MutexGuard<'_, Network> {
        self.network
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl RemoteTransport for Partitioned {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        let mut network = self.network();
        network.connects += 1;
        let latency = network.latency;
        network.advance(latency);
        let reachable = network.reachable;
        network.open = reachable;
        drop(network);
        if !reachable {
            return future::ready(Err(RemoteError::Transport("connection refused".to_owned())))
                .boxed();
        }
        self.network().log.push(Vec::new());
        self.signals.reset();
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        let mut network = self.network();
        let open = network.open;
        if let (true, Some(connection)) = (open, network.log.last_mut()) {
            connection.push(message);
        }
        drop(network);
        future::ready(if open {
            Ok(())
        } else {
            Err(RemoteError::Transport("not connected".to_owned()))
        })
        .boxed()
    }

    fn receive(&mut self, timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = self.signals.try_next_event().unwrap_or_else(|| {
            self.network()
                .advance(u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX));
            Ok(TransportEvent::Timeout)
        });
        future::ready(event).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        async move { self.signals.next_event().await }.boxed()
    }

    fn arm_wake(&mut self, delay: Duration) {
        let mut network = self.network();
        let at = network.clock.monotonic_ms() + u64::try_from(delay.as_millis()).unwrap();
        network.timers.push(at);
    }

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

#[derive(Clone, Copy, Debug, hegel::PrettyPrintable)]
enum Cut {
    /// The host asks the actor for a turn, which connects if the socket is down.
    Pull,
    /// The host asks for a turn after a local commit, which dispatches what the store queued.
    Push,
    Down,
    Up,
    Wait(u64),
    Latency(u64),
}

impl Cut {
    fn draw(tc: &hegel::TestCase) -> Vec<Self> {
        let count = tc.draw(gs::integers::<usize>().max_value(16));
        (0..count)
            .map(|_| match tc.draw(gs::integers::<u8>().max_value(5)) {
                0 => Self::Pull,
                1 => Self::Push,
                2 => Self::Down,
                3 => Self::Up,
                4 => Self::Wait(tc.draw(gs::integers::<u64>().max_value(2 * PACE))),
                _ => Self::Latency(tc.draw(gs::integers::<u64>().max_value(LATENCY))),
            })
            .collect()
    }
}

static STORES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The pace a lost connection is retried at, and the longest connect the draw makes.
const PACE: u64 = 250;
const LATENCY: u64 = 400;

/// Polls the actor and every turn the host asked for until none moves.
fn settle(actor: &mut BoxFuture<'_, RemoteResult<()>>, pulls: &mut Vec<BoxFuture<'_, bool>>) {
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    for _ in 0..64 {
        assert!(actor.as_mut().poll(&mut cx).is_pending(), "the actor ended");
        pulls.retain_mut(|pull| pull.as_mut().poll(&mut cx).is_pending());
    }
}

/// Drives an actor through a drawn partition schedule over a deployment that never answers, then
/// makes the deployment reachable for good: the actor reconnects within one retry pace and a
/// connect, whatever the host did meanwhile, however the partition came and went, however long
/// each connect took, and whichever host turns connected on the actor's behalf while one of its
/// reconnect wakes was in flight. Returns the network, with every connection's traffic.
fn partitioned(tc: &hegel::TestCase, held: bool) -> Arc<Mutex<Network>> {
    let cuts = Cut::draw(tc);
    let clock = StepClock::default();
    let (host, signals) = HostIngress::new();
    let network = Arc::new(Mutex::new(Network {
        clock: clock.clone(),
        host,
        reachable: true,
        open: false,
        connects: 0,
        latency: 0,
        timers: Vec::new(),
        log: Vec::new(),
    }));
    let store = test_store(&format!(
        "remote-reconnect-partition-{}.db",
        STORES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    if held {
        for (seq, id) in ["first", "second"].into_iter().enumerate() {
            let seq = i64::try_from(seq).unwrap() + 1;
            storage::testkit::envelope_write(&store, id, seq, &replay_envelope_json(id, seq), seq)
                .unwrap();
        }
    }
    let mut config = test_config();
    config.watch = true;
    let driver = RemoteDriver::open(
        config,
        super::stepped::Stepped::new(store, super::stepped::Pace::default()),
        Partitioned {
            network: Arc::clone(&network),
            signals,
        },
        clock.clone(),
        remote::testkit::Unreachable,
        remote::testkit::Unreachable,
    );
    let handle = driver.handle();
    if held {
        handle
            .queue_scope_write(crate::held(vec![deployment::subscription(0, 1)]))
            .unwrap();
    }
    let mut actor = driver.run(|_| {}).boxed();
    let mut pulls: Vec<BoxFuture<'_, bool>> = Vec::new();
    let lock = || {
        network
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    settle(&mut actor, &mut pulls);
    for cut in cuts {
        match cut {
            Cut::Pull | Cut::Push => {
                let handle = handle.clone();
                let local = matches!(cut, Cut::Push);
                pulls.push(async move { handle.pull_ready(local).await.is_ok() }.boxed());
            }
            Cut::Down => lock().down(),
            Cut::Up => lock().reachable = true,
            Cut::Wait(ms) => lock().advance(ms),
            Cut::Latency(ms) => lock().latency = ms,
        }
        settle(&mut actor, &mut pulls);
    }

    lock().reachable = true;
    let (started, connects) = {
        let network = lock();
        (clock.monotonic_ms(), network.connects)
    };
    let bound = PACE + 2 * LATENCY;
    while !lock().open && clock.monotonic_ms() - started <= bound {
        lock().advance(10);
        settle(&mut actor, &mut pulls);
    }
    settle(&mut actor, &mut pulls);
    {
        let network = lock();
        assert!(
            network.open,
            "no reconnect within {bound} ms of the deployment being reachable: {} connects, \
             timers {:?}",
            network.connects - connects,
            network.timers,
        );
        assert!(
            network.connects - connects <= 2,
            "{} connects to reconnect",
            network.connects - connects
        );
    }
    drop(pulls);
    drop(actor);
    network
}

fn hegel_settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(200)
        .derandomize(true)
        .suppress_health_check([hegel::HealthCheck::TooSlow])
}

#[test]
fn an_idle_actor_reconnects_once_the_deployment_is_reachable_again() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        partitioned(&tc, false);
    })
    .settings(hegel_settings())
    .run();
}

/// Every connection after the first that carried anything opens by re-sending the session, ahead
/// of anything else it carries: its identity, then the whole query set from version zero, then
/// every mutation the deployment has not answered, in request order. That holds whichever path
/// connected (the actor's wake, a host pull, a dispatch), and the connection open at the end
/// carries it, so a reconnect never leaves the deployment holding no queries or no mutations
/// until it happens to refuse a stale version.
#[test]
fn every_reconnect_re_sends_the_query_set_and_every_pending_mutation_first() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let network = partitioned(&tc, true);
        let network = network
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut pending = BTreeSet::new();
        let mut carried = false;
        let last = network.log.len().saturating_sub(1);
        for (index, connection) in network.log.iter().enumerate() {
            let mut messages = connection
                .iter()
                .filter(|message| !matches!(message, ClientMessage::Authenticate { .. }));
            if carried && (index == last || !connection.is_empty()) {
                assert!(
                    matches!(
                        messages.next(),
                        Some(ClientMessage::ModifyQuerySet {
                            base_version: 0,
                            ..
                        })
                    ),
                    "connection {index} did not open with the query set: {connection:?}"
                );
                let resent: Vec<u32> = messages
                    .by_ref()
                    .take(pending.len())
                    .filter_map(|message| match message {
                        ClientMessage::Mutation { request_id, .. } => Some(*request_id),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    resent,
                    pending.iter().copied().collect::<Vec<u32>>(),
                    "connection {index} did not re-send every pending mutation first"
                );
            }
            let mut version = 0;
            for message in connection {
                match message {
                    ClientMessage::ModifyQuerySet {
                        base_version,
                        new_version,
                        ..
                    } => {
                        assert_eq!(
                            *base_version, version,
                            "connection {index} names a query set it never sent"
                        );
                        version = *new_version;
                    }
                    ClientMessage::Mutation { request_id, .. } => {
                        pending.insert(*request_id);
                    }
                    _ => {}
                }
                carried = true;
            }
        }
    })
    .settings(hegel_settings())
    .run();
}

/// A session's first connection authenticates with the token it fetched unforced; only a
/// connection that resumes the session asks for a fresh one, once.
#[test]
fn only_a_resumed_connection_forces_a_fresh_token() {
    crate::task::block_on(async move {
        use remote::{AuthTokenFetcher, AuthenticationToken};

        let trace = Arc::new(Mutex::new(TransportTrace::default()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&asked);
        let fetcher: AuthTokenFetcher = Box::new(move |force| {
            recorded
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(force);
            async { Ok(AuthenticationToken::User("jwt".to_owned())) }.boxed()
        });
        let mut driver = test_driver(
            test_store("remote-first-connect-token.db"),
            TraceTransport {
                trace: Arc::clone(&trace),
            },
        );
        driver.session.config.auth = remote::config::RemoteAuth::Fetcher(Arc::new(fetcher));
        driver.session.ensure_connected().await.unwrap();
        let first = asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(first, vec![false], "the first connection forced a token");
        assert!(driver.session.reconnect("lost".to_owned()).await.unwrap());
        let resumed = asked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(
            resumed,
            vec![false, true],
            "a resumed connection kept its token"
        );
    });
}

/// A transport whose every connect fails, transiently or not.
struct Failing {
    transient: bool,
}

impl RemoteTransport for Failing {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Err(if self.transient {
            RemoteError::Transport("connection refused".to_owned())
        } else {
            RemoteError::DeploymentMismatch("the deployment refused the session".to_owned())
        }))
        .boxed()
    }

    fn send(&mut self, _message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Err(RemoteError::Transport("not connected".to_owned()))).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        future::ready(Ok(TransportEvent::Timeout)).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        future::ready(Ok(TransportEvent::Timeout)).boxed()
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// A reconnect that fails transiently is retried later; one that fails otherwise is the actor's
/// error, never swallowed as a retry.
#[test]
fn a_reconnect_retries_only_a_transient_failure() {
    crate::task::block_on(async move {
        for transient in [true, false] {
            let mut driver = test_driver(
                test_store(&format!("remote-reconnect-failure-{transient}.db")),
                Failing { transient },
            );
            let reconnected = driver.session.reconnect("lost".to_owned()).await;
            if transient {
                assert!(matches!(reconnected, Ok(false)), "{reconnected:?}");
            } else {
                assert!(
                    reconnected
                        .as_ref()
                        .is_err_and(|error| !error.is_transient()),
                    "{reconnected:?}"
                );
            }
            assert!(!driver.session.connected);
        }
    });
}
