//! A Linear detail read (an issue, its label links and its comments, each through its `by_issue`
//! index) on a cold store decodes the blocks its keys sit in and no others: the issue's row block,
//! each index's entries and the rows they name, however large the store.

use crate::support;

use storage::{Bound, ColValue, DocRead, EmbeddedStore, ReadSpec};
use support::linear::{id, load, schema, Random};
use testkit::{Dimension, Scaling, Shape, Work};

const DETAILS: usize = 200;

fn page(table: &str, issue: &str) -> DocRead {
    DocRead::Page(ReadSpec {
        table: table.into(),
        index: Some("by_issue".into()),
        bounds: Some(vec![Bound::Eq {
            value: ColValue::Text(issue.to_owned()),
        }]),
        page_size: Some(64),
        ..ReadSpec::default()
    })
}

/// Blocks decoded and heap blocks allocated by detail reads of `DETAILS` drawn issues, on a store
/// of `issues` reopened cold.
///
/// Law: a cold detail read decodes at most the issue's row block, one block of each index's
/// entries, and the blocks its links' and comments' rows span; and allocates a bounded number of
/// heap blocks for it (230 before a key field was allocated once at its decoded length, a scan's
/// column names were borrowed, and a page's cursor shape was built only when it has a cursor).
fn decoded(shape: &Shape) -> Work {
    let issues = shape.count("issues");
    let path = storage::testkit::Scratch::path("detail.db");
    let text = path.to_str().expect("utf-8");
    {
        let store = EmbeddedStore::open(text, "", "").expect("open");
        store.setup(&schema()).expect("setup");
        load(&store, issues);
        store.maintenance().drain().expect("drain");
        store.close().expect("close");
    }
    let store = EmbeddedStore::open(text, "", "").expect("reopen");
    store.setup(&schema()).expect("setup");
    let mut random = Random(9);
    let before = store.decoded();
    let (usage, ()) = crate::HEAP.measure(|| {
        for _ in 0..DETAILS {
            let issue = id(
                "issues",
                random.below(u32::try_from(issues).expect("issues")) as usize,
            );
            let reads = [
                DocRead::Doc {
                    table: "issues".into(),
                    id: issue.clone(),
                    fields: None,
                },
                page("issueLabels", &issue),
                page("comments", &issue),
            ];
            let answers = store.doc().read_batch(&reads).expect("detail");
            assert!(answers.iter().all(Result::is_ok));
        }
    });
    let blocks = store.decoded() - before;
    #[expect(clippy::cast_precision_loss, reason = "small counts")]
    let (per, allocations) = (
        blocks as f64 / DETAILS as f64,
        usage.blocks as f64 / DETAILS as f64,
    );
    println!(
        "DETAIL {issues} issues: {blocks} blocks decoded for {DETAILS} cold details ({per:.2} each), {allocations:.1} heap blocks each"
    );
    assert!(
        per <= 4.0,
        "{issues} issues: a cold detail decoded {per:.2} blocks"
    );
    assert!(
        allocations <= 180.0,
        "{issues} issues: a cold detail allocated {allocations:.1} heap blocks"
    );
    Work::new()
        .with("blocks", u64::try_from(blocks).expect("blocks"))
        .with("allocations", usage.blocks)
}

#[test]
fn a_cold_detail_decodes_only_the_blocks_its_keys_sit_in_as_it_scales() {
    // A small store's details share blocks a larger one's do not, so the decoded blocks may rise
    // to the law's four per detail, and no further.
    Scaling::new(&[Dimension::flat("issues", 500, 1_000)])
        .slack("blocks", 4 * DETAILS as u64)
        .run(support::settings(2), decoded);
}
