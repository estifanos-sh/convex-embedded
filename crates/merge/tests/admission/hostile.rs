//! Hostile inputs both languages refuse, drawn rather than recorded.
#![cfg(feature = "testkit")]

use crate::history;

use hegel::{generators as gs, Generator, Hegel, TestCase};
use merge::{
    decode_group,
    protocol::{Container, ContainerKind},
    Engine, Refusal,
};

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
            Engine::new(&[Container {
                id: String::new(),
                kind: root,
            }])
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
