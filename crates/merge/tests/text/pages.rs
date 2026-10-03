use std::hint::black_box;

use merge::protocol::{
    CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, Operation,
    TextMarkAffinity,
};
use merge::Engine;

use crate::HEAP;

fn measure(run: impl FnOnce()) -> (usize, usize) {
    let usage = HEAP.measure(run).0;
    (
        usize::try_from(usage.blocks).expect("blocks"),
        usize::try_from(usage.allocated).expect("bytes"),
    )
}

struct Doc {
    engine: Engine,
    counter: u64,
}

impl Doc {
    fn push(&mut self, operation: impl FnOnce(String) -> Operation) -> String {
        self.counter += 1;
        let id = format!("actor:{}", self.counter);
        self.engine
            .deliver(&Group {
                lineage: [0; 32],
                id: id.clone(),
                actor_id: "actor".to_owned(),
                counter: self.counter.to_string(),
                epoch: "1".to_owned(),
                dependency_group_ids: (self.counter > 1)
                    .then(|| format!("actor:{}", self.counter - 1))
                    .into_iter()
                    .collect(),
                context_root: None,
                witness: merge::witness::Witness::default(),
                operations: vec![operation(format!("{id}:0"))],
            })
            .unwrap();
        format!("{id}:0")
    }

    fn insert(&mut self, after: String, text: String) -> String {
        self.push(|id| Operation::TextInsert {
            id,
            container_id: "text".to_owned(),
            after_scalar_id: Some(after),
            text,
        })
    }
}

/// `A`, `size` scalars in insertions of 64, then `B`, under `marks` marks over `A` and `B`
/// written before the interior, so each of them covers every interior scalar.
fn document(size: usize, marks: usize, hidden: bool) -> Doc {
    let mut doc = Doc {
        engine: Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .unwrap(),
        counter: 0,
    };
    let ends = doc.push(|id| Operation::TextInsert {
        id,
        container_id: "text".to_owned(),
        after_scalar_id: None,
        text: "AB".to_owned(),
    });
    for mark in 0..marks {
        doc.push(|id| Operation::TextMarkAssign {
            id,
            container_id: "text".to_owned(),
            scalar_ids: vec![format!("{ends}/0"), format!("{ends}/1")],
            key: format!("k{}", mark % 4),
            value: CanonicalValue::Boolean { value: true },
            affinity: Some(TextMarkAffinity {
                start: MarkBoundaryAffinity::Fixed,
                end: MarkBoundaryAffinity::Fixed,
            }),
        });
    }
    let mut after = format!("{ends}/0");
    let mut interior = Vec::new();
    for _ in 0..size / 64 {
        let insert = doc.insert(after, "x".repeat(64));
        interior.extend((0..64).map(|offset| format!("{insert}/{offset}")));
        after = format!("{insert}/63");
    }
    if hidden {
        let middle = interior.len() / 2;
        let mut retracted = interior[..middle].to_vec();
        retracted.extend_from_slice(&interior[middle + 64..]);
        for scalars in retracted.chunks(4_096) {
            doc.push(|id| Operation::TextRetract {
                id,
                container_id: "text".to_owned(),
                scalar_ids: scalars.to_vec(),
            });
        }
    }
    doc
}

fn page(doc: &Doc, start: usize, take: usize) -> (usize, usize) {
    measure(|| {
        let page = doc
            .engine
            .materialized()
            .text_scalars("text", start)
            .unwrap()
            .take(take)
            .collect::<Vec<_>>();
        assert_eq!(page.len(), take);
        black_box(page);
    })
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release allocation gate")]
fn marked_page_allocations_follow_the_page_not_the_text() {
    let mut rows = Vec::new();
    for hidden in [false, true] {
        for size in [4_096, 16_384, 102_400] {
            for marks in [0, 1, 64] {
                let doc = document(size, marks, hidden);
                let start = if hidden { 1 } else { size / 2 };
                for take in [1, 64] {
                    let cold = page(&doc, start, take);
                    let warm = page(&doc, start, take);
                    eprintln!(
                        "TEXT_ALLOC hidden={hidden} N={size} M={marks} k={take} cold={}/{}B warm={}/{}B",
                        cold.0, cold.1, warm.0, warm.1
                    );
                    rows.push((hidden, size, marks, take, cold, warm));
                }
            }
        }
    }
    for (hidden, size, marks, take, cold, warm) in &rows {
        let (_, _, _, _, small_cold, small_warm) = rows
            .iter()
            .find(|row| row.0 == *hidden && row.1 == 4_096 && row.2 == *marks && row.3 == *take)
            .unwrap();
        assert!(
            warm.1 <= small_warm.1 + 4_096 && cold.1 <= small_cold.1 * 2 + 8_192,
            "hidden={hidden} N={size} M={marks} k={take}: cold {cold:?} warm {warm:?} vs {small_cold:?} {small_warm:?}"
        );
        assert!(
            warm.0 <= take * 16 + marks * 4 + 64,
            "hidden={hidden} N={size} M={marks} k={take}: {} allocations",
            warm.0
        );
    }
}
