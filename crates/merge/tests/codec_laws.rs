//! The codec's laws over drawn groups of every operation kind: every frame the encoder writes
//! decodes, every checkpoint of them delimits the same frames, and the prelude refuses what it
//! must before the body is read. TypeScript is held to the same bytes by the parity property.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use hegel::{generators as gs, Generator, Hegel, TestCase};
use merge::{
    checkpoint::Checkpoint, decode_group, protocol::ContainerKind, Prelude, Update, WireError,
};

fn drawn(tc: &TestCase) -> Vec<Vec<u8>> {
    let root = tc.draw(
        gs::sampled_from(vec![
            ContainerKind::Map,
            ContainerKind::Text,
            ContainerKind::Count,
            ContainerKind::Set,
        ])
        .print_as_debug(),
    );
    history::frames(tc, root)
}

/// Every authored frame decodes, and so does the checkpoint and the update of all of them, to the
/// same frames in the same order; an update of none is `truncated`, since an update carries at
/// least one frame.
#[test]
fn every_drawn_frame_and_bundle_decodes() {
    Hegel::new(|tc: TestCase| {
        let frames = drawn(&tc);
        for frame in &frames {
            let group = decode_group(frame).expect("an authored frame decodes");
            assert!(!group.operations.is_empty());
        }
        let page = Checkpoint::new(frames.iter().map(Vec::as_slice).collect()).encode();
        if frames.is_empty() {
            assert!(matches!(Update::decode(&page), Err(WireError::Truncated)));
            return;
        }
        let bundle = Update::decode(&page).expect("a checkpoint of authored frames decodes");
        assert_eq!(
            bundle.frames(),
            frames.iter().map(Vec::as_slice).collect::<Vec<_>>()
        );
    })
    .settings(history::settings(300))
    .run();
}

/// A frame cut anywhere, one whose declared length disagrees with it, one naming the all-zero
/// actor, and one declaring no operations are each refused.
#[test]
fn every_drawn_frame_refuses_its_prelude_faults() {
    Hegel::new(|tc: TestCase| {
        let frames = drawn(&tc);
        if frames.is_empty() {
            return;
        }
        let frame = &frames[tc.draw(gs::integers::<usize>().max_value(frames.len() - 1))];
        let cut = tc.draw(gs::integers::<usize>().max_value(frame.len() - 1));
        assert!(decode_group(&frame[..cut]).is_err(), "a cut at {cut}");

        let mut declared = frame.clone();
        declared[3] = declared[3].wrapping_add(tc.draw(gs::integers::<u8>().min_value(1)));
        assert_eq!(
            decode_group(&declared),
            Err(WireError::DeclaredLengthMismatch)
        );

        let mut zero = frame.clone();
        zero[4..20].fill(0);
        assert_eq!(decode_group(&zero), Err(WireError::ZeroActor));

        let mut empty = frame.clone();
        let count = Prelude::offset("operationCount").expect("count");
        empty[count..count + 2].fill(0);
        assert!(matches!(
            decode_group(&empty),
            Err(WireError::EmptyGroup
                | WireError::DeclaredLengthMismatch
                | WireError::TrailingBytes)
        ));
    })
    .settings(history::settings(300))
    .run();
}
