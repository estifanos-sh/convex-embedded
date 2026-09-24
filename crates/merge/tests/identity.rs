//! The public identity derivations: an authenticated key is never the unauthenticated one, and
//! provisional lineages separate every insert that differs in any part, under either key.
#![cfg(feature = "testkit")]

#[path = "support/history.rs"]
mod history;

use hegel::{generators as gs, Hegel, TestCase};
use merge::checkpoint::{authenticated_identity_key, unauthenticated_identity_key, FieldLineage};

fn text(tc: &TestCase) -> String {
    tc.draw(gs::text().max_size(24))
}

#[test]
fn drawn_identities_and_provisional_lineages_are_distinct() {
    Hegel::new(|tc: TestCase| {
        let token = text(&tc);
        let authenticated = authenticated_identity_key(&token).expect("a short token derives");
        assert_ne!(authenticated, unauthenticated_identity_key());
        let key = if tc.draw(gs::booleans()) {
            authenticated
        } else {
            unauthenticated_identity_key()
        };
        let inserts: Vec<(String, u32, String, String)> = tc.draw(
            gs::vecs(hegel::tuples!(
                gs::text().max_size(8),
                gs::integers::<u32>().max_value(3),
                gs::text().max_size(8),
                gs::text().max_size(8),
            ))
            .min_size(2)
            .max_size(6)
            .unique(true),
        );
        let lineages: std::collections::BTreeSet<[u8; 32]> = inserts
            .iter()
            .map(|(mutation, ordinal, table, field)| {
                let FieldLineage::Provisional { digest } =
                    FieldLineage::from_insert_provenance(&key, mutation, *ordinal, table, field)
                        .expect("bounded provenance derives")
                else {
                    panic!("insert provenance is provisional");
                };
                digest
            })
            .collect();
        assert_eq!(lineages.len(), inserts.len());
    })
    .settings(history::settings(200))
    .run();
}
