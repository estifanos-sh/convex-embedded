//! Hostile inputs both languages refuse, drawn rather than recorded.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use hegel::{generators as gs, Generator, Hegel, TestCase};
use merge::{checkpoint::Checkpoint, protocol::ContainerKind};

const ROOT: std::ops::Range<usize> = 36..68;

/// A carried checkpoint refuses a frame whose context root its leaves do not digest to, whatever
/// epoch it is carried into, and carrying the honest frames before it into their own epoch changes
/// nothing: a rekey never launders a root.
#[test]
fn a_carried_checkpoint_refuses_any_root_its_leaves_do_not_digest_to() {
    Hegel::new(|tc: TestCase| {
        let root = tc
            .draw(gs::sampled_from(vec![ContainerKind::Map, ContainerKind::Text]).print_as_debug());
        let frames = history::frames(&tc, root);
        if frames.is_empty() {
            return;
        }
        let at = tc.draw(gs::integers::<usize>().max_value(frames.len() - 1));
        let fill = tc.draw(gs::integers::<u8>());
        let mut forged = frames.clone();
        forged[at][ROOT].fill(fill);
        if forged[at] == frames[at] {
            return;
        }
        let page = Checkpoint::new(forged.iter().map(Vec::as_slice).collect()).encode();
        let checkpoint = Checkpoint::decode(&page).expect("the page decodes");
        for epoch in [0, 1, 2] {
            assert!(checkpoint.rekey(epoch).is_err(), "epoch {epoch}");
        }
        let honest = Checkpoint::new(frames[..at].iter().map(Vec::as_slice).collect()).encode();
        assert_eq!(
            Checkpoint::decode(&honest).expect("prefix").rekey(0),
            Ok(honest.clone()),
            "carrying an honest page into its own epoch changes nothing"
        );
    })
    .settings(history::settings(200))
    .run();
}
