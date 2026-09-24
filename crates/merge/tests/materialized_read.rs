//! Materialized reads over drawn histories: a text reads the same scalars plain as rich, and a
//! tree renders every node at a real placement, at every prefix of a delivery.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use merge::engine::Engine;

fn assert_plain_text_matches_rich(engine: &Engine, container: &str, name: &str) {
    let rich = engine
        .materialized()
        .text(container)
        .expect("active text container");
    let plain = engine
        .materialized()
        .plain_text(container)
        .expect("active text container");
    assert!(plain.iter().all(|scalar| scalar.marks.is_empty()));
    assert_eq!(
        plain
            .iter()
            .map(|scalar| {
                (
                    &scalar.scalar_id,
                    &scalar.production_scalar_id,
                    scalar.value,
                )
            })
            .collect::<Vec<_>>(),
        rich.iter()
            .map(|scalar| {
                (
                    &scalar.scalar_id,
                    &scalar.production_scalar_id,
                    scalar.value,
                )
            })
            .collect::<Vec<_>>(),
        "{name}"
    );
}

/// At every prefix of a drawn delivery, a text reads the same scalars plain as rich, and every
/// rendered tree node, cycle-broken ones included, stands at a real placement.
#[test]
fn every_prefix_of_a_drawn_history_reads_text_plain_as_rich_and_trees_at_real_placements() {
    use hegel::{generators as gs, Generator, Hegel, TestCase};
    use merge::protocol::{Container, ContainerKind};
    Hegel::new(|tc: TestCase| {
        let root = tc.draw(
            gs::sampled_from(vec![ContainerKind::Text, ContainerKind::Tree]).print_as_debug(),
        );
        let groups = history::groups(&tc, root);
        let order = history::order(&tc, groups.len());
        let mut engine = Engine::new(
            "0",
            &[Container {
                id: String::new(),
                kind: root,
            }],
        )
        .expect("an empty field");
        for index in order {
            engine.deliver(&groups[index]).expect("a group delivers");
            match root {
                ContainerKind::Text => assert_plain_text_matches_rich(&engine, "", "drawn"),
                _ => {
                    for entry in engine.materialized().tree("").into_iter().flatten() {
                        assert!(!entry.position_id.is_empty());
                    }
                }
            }
        }
    })
    .settings(history::settings(200))
    .run();
}
