//! Hostile inputs both languages refuse, drawn rather than recorded.
#![cfg(feature = "testkit")]

use crate::history;

use hegel::{generators as gs, Generator, Hegel, TestCase};
use merge::{
    checkpoint::Checkpoint,
    decode_group,
    protocol::{Container, ContainerKind},
    Engine, Refusal,
};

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

/// Any drawn history authored for one field is refused by every other as `foreignField`, group
/// by group, and changes nothing there; its own field applies it. The lineage a frame names is
/// the only thing that differs between the two deliveries.
#[test]
fn a_history_authored_for_one_field_is_refused_by_another() {
    Hegel::new(|tc: TestCase| {
        let root = tc
            .draw(gs::sampled_from(vec![ContainerKind::Map, ContainerKind::Text]).print_as_debug());
        let own: [u8; 32] = std::array::from_fn(|_| tc.draw(gs::integers::<u8>()));
        let other = own.map(|byte| byte ^ tc.draw(gs::integers::<u8>().min_value(1)));
        let frames = history::frames_in(&tc, root, own);
        let field = |lineage| {
            Engine::new(
                "0",
                &[Container {
                    id: String::new(),
                    kind: root,
                }],
            )
            .expect("an empty field")
            .scoped(lineage)
        };
        let empty = field(other).observe();
        let mut home = field(own);
        let mut away = field(other);
        for frame in &frames {
            let group = decode_group(frame).expect("an authored frame decodes");
            assert_eq!(
                group.lineage, own,
                "a frame names the field it was authored for"
            );
            home.deliver(&group).expect("a group delivers");
            away.deliver(&group).expect("a group delivers");
            assert_eq!(home.refusal(&group.id), None, "its own field refused it");
            assert_eq!(away.refusal(&group.id), Some(Refusal::ForeignField));
        }
        assert_eq!(away.observe(), empty, "a refused group changed the field");
    })
    .settings(history::settings(200))
    .run();
}
