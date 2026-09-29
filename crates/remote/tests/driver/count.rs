//! A turn's tick counts what the turn put on the wire: over a drawn history of queries the app
//! holds, pages it reads on and drops, writes on the deployment and replays it refuses, every
//! turn, native pull or browser ready turn yielding at a drawn point, reports as sent exactly the
//! messages the deployment received during it.

use hegel::generators as gs;

use super::deployment::*;
use super::*;

/// How a turn is driven: a native pull, or a browser actor's ready turn that yields after its
/// drawn number of checks.
#[derive(Clone, Copy, Debug)]
enum Turn {
    Pull,
    Ready(usize),
}

/// Runs drawn turns, at least one, until the device settles, checking each turn's count against
/// the wire.
fn turns(device: &mut Device, tc: &hegel::TestCase) {
    let mut idle = 0;
    loop {
        let turn = if tc.draw(gs::booleans()) {
            Turn::Pull
        } else {
            Turn::Ready(tc.draw(gs::integers::<usize>().max_value(2)))
        };
        let before = device.model().sent.len();
        let tick = match turn {
            Turn::Pull => crate::task::block_on(device.driver().pull(|| false)),
            Turn::Ready(checks) => {
                let mut asked = 0;
                crate::task::block_on(device.driver().ready(false, move || {
                    asked += 1;
                    asked > checks
                }))
            }
        }
        .unwrap();
        let sent = device.model().sent.len() - before;
        assert_eq!(
            tick.sent, sent,
            "a {turn:?} turn reports the messages it sent"
        );
        idle = if sent == 0 && tick.rows_applied == 0 {
            idle + 1
        } else {
            0
        };
        assert!(idle < 16, "the device stopped moving short of settled");
        if device.settled() {
            return;
        }
    }
}

/// Queues a replay the deployment refuses on its direct call, and dirties a held page the
/// deployment lists only once it has answered that call: the replay's resend is then still on
/// the socket's outbound queue when the page's re-run reconnects the lane and flushes it.
fn refused_behind_a_rerun(device: &mut Device, seq: i64, row: &str) {
    let id = format!("m{seq}");
    let store = device.driver().db();
    storage::testkit::envelope_write(&store, &id, seq, &replay_envelope_json(&id, seq), seq)
        .unwrap();
    let mut model = device.model();
    model
        .settlements
        .push_back(FunctionResult::ConvexError(ConvexError {
            message: "EMBEDDED_DIVERGENCE failed the replicated mutation".to_owned(),
            data: settlement_error("EMBEDDED_DIVERGENCE"),
        }));
    model
        .settlements
        .push_back(rejected_push_result(&id, "EMBEDDED_DIVERGENCE"));
    model.offline = true;
    let group = model.rows.get(row).map_or(0, |held| held.group);
    model.write(row, Some(Row::new(group, "refused")));
    model.offline = false;
}

#[test]
fn a_turn_reports_as_sent_exactly_what_reached_the_deployment() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("count-sent.db", seeded(2, 8));
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        let mut seq = 0;
        for _ in 0..steps {
            let group = tc.draw(gs::integers::<u8>().max_value(1));
            match tc.draw(gs::integers::<u8>().max_value(4)) {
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
                3 if !device.scope.is_empty() => {
                    let held = device
                        .model()
                        .pages
                        .values()
                        .flat_map(|page| page.members.iter().map(|(id, _)| id.clone()))
                        .collect::<Vec<_>>();
                    if !held.is_empty() {
                        seq += 1;
                        let row = tc.draw(gs::sampled_from(held));
                        refused_behind_a_rerun(&mut device, seq, &row);
                    }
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
            turns(&mut device, &tc);
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}
