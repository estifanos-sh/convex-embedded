use std::cell::RefCell;
use std::collections::BTreeMap;

use sequence::Writer;

use crate::Subscribed;

type Text = (Writer, String, u128);

#[derive(Default)]
struct Tally {
    clock: u64,
    brought: BTreeMap<Text, Vec<(u64, u64)>>,
    subscriptions: BTreeMap<u64, Subscription>,
}

#[derive(Default)]
struct Subscription {
    held: u64,
    lacked: u64,
    brought: BTreeMap<Text, u64>,
}

thread_local! {
    static TALLY: RefCell<Tally> = RefCell::default();
}

pub(crate) fn subscribed() -> Subscribed {
    TALLY.with_borrow_mut(|tally| {
        tally.clock += 1;
        Subscribed {
            number: tally.clock,
        }
    })
}

pub(crate) fn weighed(
    subscription: Subscribed,
    text: (Writer, &str, u128),
    version: u64,
    holding: Option<u64>,
    documents: &[(Option<u32>, usize)],
) {
    let text = (text.0, text.1.to_owned(), text.2);
    TALLY.with_borrow_mut(|tally| {
        tally.clock += 1;
        let now = tally.clock;
        let made = match subscription.number {
            0 => now,
            number => number,
        };
        let brought = tally.brought.entry(text.clone()).or_default();
        let stood = brought
            .iter()
            .rev()
            .find(|(at, _)| *at < made)
            .map(|(_, stood)| *stood);
        brought.push((now, version));
        let subscription = tally.subscriptions.entry(made).or_default();
        let own = subscription.brought.insert(text, version);
        let since = holding.and_then(|holding| stood.map(|stood| stood.min(holding)).max(own));
        for (written, length) in documents {
            match (since, written) {
                (Some(since), Some(written)) if u64::from(*written) <= since => {
                    subscription.held += *length as u64;
                }
                _ => subscription.lacked += *length as u64,
            }
        }
    });
}

#[must_use]
pub fn outweighed() -> Option<(u64, u64)> {
    TALLY.with_borrow(|tally| {
        tally
            .subscriptions
            .values()
            .find(|subscription| subscription.held > 2 * subscription.lacked)
            .map(|subscription| (subscription.held, subscription.lacked))
    })
}

pub fn clear() {
    TALLY.take();
}
