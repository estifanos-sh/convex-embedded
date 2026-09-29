//! A turn's tick counts what the turn put on the wire: over a drawn history of queries the app
//! holds, pages it reads on and drops, and writes on the deployment, every pull turn reports as
//! sent exactly the messages the deployment received during it.

use hegel::generators as gs;

use super::deployment::*;
use super::*;

/// Runs pull turns until the device settles, checking each turn's count against the wire.
fn turns(device: &mut Device) {
    let mut idle = 0;
    while !device.settled() {
        let before = device.model().sent.len();
        let tick = crate::task::block_on(device.driver().pull(|| false)).unwrap();
        let sent = device.model().sent.len() - before;
        assert_eq!(tick.sent, sent, "a turn reports the messages it sent");
        idle = if sent == 0 && tick.rows_applied == 0 {
            idle + 1
        } else {
            0
        };
        assert!(idle < 8, "the device stopped moving short of settled");
    }
}

#[test]
fn a_turn_reports_as_sent_exactly_what_reached_the_deployment() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("count-sent.db", seeded(2, 8));
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        for _ in 0..steps {
            let group = tc.draw(gs::integers::<u8>().max_value(1));
            match tc.draw(gs::integers::<u8>().max_value(3)) {
                0 => {
                    let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(6));
                    let entry = subscription(group, items);
                    if !device.scope.contains(&entry) {
                        device.scope.push(entry);
                    }
                }
                1 => {
                    let held = device.scope.clone();
                    if let Some(entry) = held.first() {
                        if let Some(cursor) = device.continued(entry) {
                            let entry = later(group, 3, &cursor);
                            if !device.scope.contains(&entry) {
                                device.scope.push(entry);
                            }
                        }
                    }
                }
                2 if !device.scope.is_empty() => {
                    let index = tc.draw(gs::integers::<usize>().max_value(device.scope.len() - 1));
                    device.scope.remove(index);
                }
                _ => {
                    let slot = tc.draw(gs::integers::<u32>().max_value(99));
                    device
                        .model()
                        .write(&format!("r{slot:06}"), Some(Row::new(group, "written")));
                }
            }
            let subscriptions = device.scope.clone();
            device
                .driver()
                .scope(RemoteScope { subscriptions })
                .unwrap();
            turns(&mut device);
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(40)
            .derandomize(true)
            .database(None),
    )
    .run();
}
