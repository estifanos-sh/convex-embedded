//! The token codecs' laws over drawn values: every token a value encodes to decodes back to that
//! value, a group token keeps its one fixed layout, and a decoder admits only canonical bytes, so
//! any byte string it reads is the one its value encodes to.

use hegel::{generators as gs, Generator, Hegel, TestCase};
use merge::token::{
    GroupTokenValue, IdentityKind, IdentityTokenValue, PositionAffinity, PositionAnchor,
    PositionContainer, PositionKind, PositionTokenValue,
};

fn settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(300)
        .derandomize(true)
        .database(None)
}

fn fixed<const N: usize>(tc: &TestCase) -> [u8; N] {
    let drawn = tc.draw(gs::vecs(gs::integers::<u8>()).min_size(N).max_size(N));
    drawn.try_into().expect("drawn at its width")
}

/// A mutation of `bytes`: one byte overwritten, one appended, or the tail cut.
fn mutated(tc: &TestCase, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let at = tc.draw(gs::integers::<usize>().max_value(bytes.len() - 1));
    match tc.draw(gs::integers::<u8>().max_value(2)) {
        0 => out[at] = tc.draw(gs::integers::<u8>()),
        1 => out.push(tc.draw(gs::integers::<u8>())),
        _ => out.truncate(at),
    }
    out
}

#[test]
fn every_group_token_round_trips_in_its_one_layout() {
    let encoded = std::sync::atomic::AtomicUsize::new(0);
    Hegel::new(|tc: TestCase| {
        let value = GroupTokenValue {
            field_lineage_key: fixed(&tc),
            epoch: tc.draw(gs::integers::<u64>()),
            raw_group_id: fixed(&tc),
        };
        let Ok(bytes) = value.encode() else {
            return;
        };
        encoded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(bytes.len(), 68);
        assert_eq!(&bytes[..4], b"CCGI");
        assert_eq!(bytes[4..36], value.field_lineage_key);
        assert_eq!(
            u64::from_be_bytes(bytes[36..44].try_into().expect("epoch")),
            value.epoch
        );
        assert_eq!(bytes[44..], value.raw_group_id);
        assert_eq!(GroupTokenValue::decode(&bytes), Ok(value));
        let changed = mutated(&tc, &bytes);
        if let Ok(read) = GroupTokenValue::decode(&changed) {
            assert_eq!(
                read.encode().expect("a read token encodes").as_slice(),
                changed
            );
        }
    })
    .settings(settings())
    .run();
    assert!(encoded.into_inner() > 100, "most drawn tokens encode");
}

#[test]
fn every_identity_token_round_trips_and_reads_only_canonical_bytes() {
    let encoded = std::sync::atomic::AtomicUsize::new(0);
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(
            gs::sampled_from(vec![
                IdentityKind::Operation,
                IdentityKind::Container,
                IdentityKind::Element,
                IdentityKind::Node,
                IdentityKind::Position,
            ])
            .print_as_debug(),
        );
        let value = IdentityTokenValue {
            kind,
            field_lineage_key: fixed(&tc),
            epoch: tc.draw(gs::integers::<u64>()),
            raw_identity: fixed(&tc),
        };
        let Ok(bytes) = value.encode() else {
            return;
        };
        encoded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(IdentityTokenValue::decode(&bytes), Ok(value));
        let changed = mutated(&tc, &bytes);
        if let Ok(read) = IdentityTokenValue::decode(&changed) {
            assert_eq!(
                read.encode().expect("a read token encodes").as_slice(),
                changed
            );
        }
    })
    .settings(settings())
    .run();
    assert!(encoded.into_inner() > 100, "most drawn tokens encode");
}

#[test]
fn every_position_token_round_trips_and_reads_only_canonical_bytes() {
    let encoded = std::sync::atomic::AtomicUsize::new(0);
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(
            gs::sampled_from(vec![
                PositionKind::Sequence,
                PositionKind::Text,
                PositionKind::Tree,
            ])
            .print_as_debug(),
        );
        let anchor = match (tc.draw(gs::integers::<u8>().max_value(2)), kind) {
            (0, _) => PositionAnchor::Start,
            (1, _) => PositionAnchor::End,
            (_, PositionKind::Text) => PositionAnchor::Scalar(fixed(&tc)),
            _ => PositionAnchor::Position(fixed(&tc)),
        };
        let value = PositionTokenValue {
            field_lineage_key: fixed(&tc),
            epoch: tc.draw(gs::integers::<u64>()),
            container: if tc.draw(gs::booleans()) {
                PositionContainer::Root
            } else {
                PositionContainer::Dynamic(fixed(&tc))
            },
            kind,
            parent: (kind == PositionKind::Tree && tc.draw(gs::booleans())).then(|| fixed(&tc)),
            affinity: match anchor {
                PositionAnchor::Start => PositionAffinity::Left,
                PositionAnchor::End => PositionAffinity::Right,
                _ if tc.draw(gs::booleans()) => PositionAffinity::Left,
                _ => PositionAffinity::Right,
            },
            anchor,
        };
        let Ok(bytes) = value.encode() else {
            return;
        };
        encoded.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(PositionTokenValue::decode(&bytes), Ok(value));
        let changed = mutated(&tc, &bytes);
        if let Ok(read) = PositionTokenValue::decode(&changed) {
            assert_eq!(read.encode().expect("a read token encodes"), changed);
        }
    })
    .settings(settings())
    .run();
    assert!(encoded.into_inner() > 100, "most drawn tokens encode");
}
