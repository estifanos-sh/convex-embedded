//! A Linear list (one team's issues in one state through `by_team_state`, a page of them) on a
//! cold store decodes the blocks its index entries and its rows sit in: the entry past the page,
//! which only tells whether more follow, costs no row block, however large the store.

use crate::support;

use storage::{Bound, ColValue, EmbeddedStore, ReadSpec};
use support::linear::{load, schema, STATES, TEAMS};

const PAGE: usize = 12;

/// Blocks decoded beyond the rows returned, heap blocks allocated, and rows returned, per cold
/// list of every team and state on a store of `issues` reopened cold.
fn listed(issues: usize) -> (f64, f64, f64) {
    let path = storage::testkit::Scratch::path(&format!("list_{issues}.db"));
    let text = path.to_str().expect("utf-8");
    {
        let store = EmbeddedStore::open(text, "", "").expect("open");
        store.setup(&schema()).expect("setup");
        load(&store, issues);
        store.wal().write().expect("checkpoint");
        store.close().expect("close");
    }
    let store = EmbeddedStore::open(text, "", "").expect("reopen");
    store.setup(&schema()).expect("setup");
    let mut lists = 0usize;
    let mut rows = 0usize;
    let mut extra = 0usize;
    let (usage, ()) = crate::HEAP.measure(|| {
        for team in 0..TEAMS {
            for state in STATES {
                let before = store.decoded();
                let page = store
                    .doc()
                    .page()
                    .read(&ReadSpec {
                        table: "issues".into(),
                        index: Some("by_team_state".into()),
                        bounds: Some(vec![
                            Bound::Eq {
                                value: ColValue::Text(format!("team-{team}")),
                            },
                            Bound::Eq {
                                value: ColValue::Text(state.to_owned()),
                            },
                        ]),
                        page_size: Some(PAGE),
                        ..ReadSpec::default()
                    })
                    .expect("list");
                let returned = page.cursor.as_ref().map_or(0, |_| PAGE);
                assert!(returned > 0, "team-{team} {state} fills no page");
                extra += (store.decoded() - before).saturating_sub(returned);
                rows += returned;
                lists += 1;
            }
        }
    });
    #[expect(clippy::cast_precision_loss, reason = "small counts")]
    let (extra, allocations, rows) = (
        extra as f64 / lists as f64,
        usage.blocks as f64 / lists as f64,
        rows as f64 / lists as f64,
    );
    println!(
        "LIST {issues} issues: {extra:.2} blocks past its {rows:.0} rows, {allocations:.1} heap blocks per cold list"
    );
    (extra, allocations, rows)
}

/// Law: a cold list decodes about one block of index entries past the blocks of the rows it
/// returns, at ten times the store as at one (1.83 at 20,000 issues while the lookahead entry's
/// row was read too, 1.12 since); and allocates a bounded number of heap blocks, whatever the
/// store's size (279 at 20,000 issues while a block's slots grew from empty, 264 since).
#[test]
fn a_cold_list_decodes_no_row_past_its_page_at_any_size() {
    for issues in [2_000, 20_000] {
        let (extra, allocations, _) = listed(issues);
        assert!(
            extra <= 1.4,
            "{issues} issues: a cold list decoded {extra:.2} blocks past its rows"
        );
        assert!(
            allocations <= 270.0,
            "{issues} issues: a cold list allocated {allocations:.1} heap blocks"
        );
    }
}
