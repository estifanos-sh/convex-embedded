//! A host wake is never lost: whatever the host offers around it — frames, closes, a reset of the
//! connection's signals — the actor's next receive after a wake answers it, by `try_next_event`
//! and by `next_event` alike, and a wake answered once is answered once.

use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use hegel::generators as gs;
use hegel::{Hegel, TestCase};
use remote::transport::{HostIngress, HostIngressReceiver, TransportEvent};

/// `next_event` polled once, as an actor that must not wait on a wake already delivered polls it.
fn polled(receiver: &mut HostIngressReceiver) -> Option<TransportEvent> {
    let future = pin!(receiver.next_event());
    match future.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(event) => Some(event.expect("an ingress signal decodes")),
        Poll::Pending => None,
    }
}

fn taken(receiver: &mut HostIngressReceiver, wait: bool) -> Option<TransportEvent> {
    if wait {
        polled(receiver)
    } else {
        receiver
            .try_next_event()
            .map(|event| event.expect("an ingress signal decodes"))
    }
}

#[test]
fn a_wake_is_answered_once_whatever_the_host_offers_around_it() {
    Hegel::new(|tc: TestCase| {
        let (host, mut receiver) = HostIngress::new();
        let wait = tc.draw(gs::booleans());
        let closes = tc.draw(gs::integers::<usize>().max_value(2));
        for _ in 0..closes {
            host.closed("closed".to_owned());
        }
        let wakes = tc.draw(gs::integers::<usize>().min_value(1).max_value(3));
        for _ in 0..wakes {
            host.wake();
        }
        if tc.draw(gs::booleans()) {
            receiver.reset();
        }
        let mut woke = 0;
        for _ in 0..=closes + wakes {
            let Some(event) = taken(&mut receiver, wait) else {
                break;
            };
            match event {
                TransportEvent::Wake => woke += 1,
                TransportEvent::Closed(_) => {}
                other => panic!("the host offered no {other:?}"),
            }
        }
        assert!(woke >= 1, "a wake was lost");
        assert!(woke <= wakes, "{woke} wakes answered for {wakes}");
        assert!(
            taken(&mut receiver, wait).is_none(),
            "a wake answered twice"
        );
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// With nothing offered, neither receive answers anything.
#[test]
fn an_idle_ingress_answers_nothing() {
    let (_host, mut receiver) = HostIngress::new();
    assert!(receiver.try_next_event().is_none());
    assert!(polled(&mut receiver).is_none());
}

/// A reset drops every frame an earlier connection left queued, however many, and the frames
/// offered after it are delivered: nothing a dropped connection sent reaches its successor.
#[test]
fn a_reset_drops_every_frame_the_earlier_connection_left() {
    Hegel::new(|tc: TestCase| {
        let (host, mut receiver) = HostIngress::new();
        let left = tc.draw(gs::integers::<usize>().max_value(200));
        for _ in 0..left {
            assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        }
        receiver.reset();
        assert!(
            receiver.try_next_event().is_none(),
            "a dropped frame was delivered"
        );
        assert!(host.frame(r#"{"type":"Ping"}"#.to_owned()));
        assert!(matches!(
            receiver.try_next_event(),
            Some(Ok(TransportEvent::ServerMessage(_)))
        ));
        assert!(receiver.try_next_event().is_none());
    })
    .settings(
        hegel::Settings::new()
            .test_cases(50)
            .derandomize(true)
            .database(None),
    )
    .run();
}
