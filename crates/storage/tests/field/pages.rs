use merge::hash::HashMap;
use std::cell::Cell;

use merge::engine::MaterializedTextScalar;
use merge::protocol::{Container, ContainerKind, Group, Operation};
use merge::Engine;

use storage::testkit::field::{page_bytes, page_runs, MergeField, PageDigest, PageStore, TextRoot};
use storage::MergeFieldKind;

/// Pages read and bytes returned since the counters were last taken.
struct Counted<'a> {
    pages: &'a HashMap<PageDigest, Vec<u8>>,
    reads: Cell<usize>,
    bytes: Cell<usize>,
}

impl PageStore for Counted<'_> {
    fn read(&self, digest: &PageDigest) -> Result<Option<Vec<u8>>, storage::StorageError> {
        let Some(page) = self.pages.get(digest).cloned() else {
            return Ok(None);
        };
        self.reads.set(self.reads.get() + 1);
        self.bytes.set(self.bytes.get() + page.len());
        Ok(Some(page))
    }
}

/// The projection of `container` as the engine renders it.
fn project(engine: &Engine, container: &str, pages: &mut HashMap<PageDigest, Vec<u8>>) -> TextRoot {
    let materialized = engine.materialized();
    TextRoot::build(
        &materialized.text_chunks(container).expect("text is active"),
        |start, count| {
            materialized
                .text_scalars(container, start)
                .expect("text is active")
                .take(count)
                .collect()
        },
        pages,
    )
    .expect("projection builds")
}

/// How many runs `scalars` form when each run is maximal: a scalar continues the one before it
/// exactly when both belong to one insertion at consecutive offsets under the same marks.
fn maximal_runs(scalars: &[MaterializedTextScalar]) -> usize {
    let located = |scalar: &MaterializedTextScalar| {
        let (insert, offset) = scalar.scalar_id.rsplit_once('/').expect("an offset");
        (
            insert.to_owned(),
            offset.parse::<u32>().expect("a numeric offset"),
        )
    };
    scalars
        .iter()
        .enumerate()
        .filter(|(at, scalar)| {
            let Some(previous) = at.checked_sub(1).map(|before| &scalars[before]) else {
                return true;
            };
            let (insert, offset) = located(scalar);
            let (previous_insert, previous_offset) = located(previous);
            !(insert == previous_insert
                && previous_offset + 1 == offset
                && previous.marks == scalar.marks
                && previous.production_scalar_id.is_some() == scalar.production_scalar_id.is_some())
        })
        .count()
}

/// The projection read from `start` must be the materialized read from `start`, scalar for scalar
/// and byte for byte in the page encoding.
fn agree(engine: &Engine, container: &str) {
    let materialized = engine.materialized();
    let whole = materialized
        .text_scalars(container, 0)
        .expect("text is active")
        .collect::<Vec<_>>();
    let mut pages = HashMap::default();
    let root = project(engine, container, &mut pages);
    assert_eq!(root.length(), whole.len());
    for start in 0..=whole.len() {
        let projected = root
            .scalars(&pages, start)
            .collect::<Result<Vec<_>, _>>()
            .expect("projection reads");
        let read = materialized
            .text_scalars(container, start)
            .expect("text is active")
            .collect::<Vec<_>>();
        assert_eq!(projected, read, "{container} from {start}");
        assert_eq!(
            page_runs(&read).expect("a leaf's runs"),
            maximal_runs(&read),
            "{container} runs from {start}"
        );
        let bytes = |scalars: Vec<MaterializedTextScalar>| page_bytes(&scalars).expect("encodes");
        assert_eq!(
            bytes(projected),
            bytes(read),
            "{container} bytes from {start}"
        );
    }
}

/// Any drawn text or doc history, admitted on the device as authored, reads every text the
/// same through its pages as through the materialized engine.
#[test]
fn every_drawn_text_reads_the_same_through_its_pages() {
    use hegel::{generators as gs, tuples, Generator, TestCase};
    use merge::testkit::{Edit, History, Step};
    hegel::Hegel::new(|tc: TestCase| {
        let (kind, root) = tc.draw(
            gs::sampled_from(vec![
                (MergeFieldKind::Text, ContainerKind::Text),
                (MergeFieldKind::Doc, ContainerKind::Map),
            ])
            .print_as_debug(),
        );
        let steps: Vec<Step> = tc
            .draw(
                gs::vecs(tuples!(
                    gs::integers::<u8>(),
                    gs::integers::<u8>(),
                    gs::vecs(tuples!(
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                        gs::integers::<u8>(),
                    ))
                    .min_size(1)
                    .max_size(3),
                ))
                .min_size(1)
                .max_size(12),
            )
            .into_iter()
            .map(|(author, peer, edits)| {
                Step(
                    author,
                    peer,
                    edits
                        .into_iter()
                        .map(|(target, action, a, b, value)| Edit(target, action, a, b, value))
                        .collect(),
                )
            })
            .collect();
        let mut field = MergeField::default();
        for frame in History::new(root).author(&steps).into_iter().flatten() {
            field
                .admit(kind, &frame)
                .expect("an authored frame is admitted");
        }
        field
            .with_materialized_engine(kind, |engine| {
                let observed = engine.observe();
                for (container, state) in observed.as_object().expect("observation") {
                    if state["kind"] == "text" {
                        agree(engine, container);
                    }
                }
                Ok(())
            })
            .expect("the field materializes");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(100)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// One text of `size` scalars written by `size / 64` insertions, each of 64.
fn long_text(size: usize) -> Engine {
    let mut engine = Engine::new(&[Container {
        id: "text".to_owned(),
        kind: ContainerKind::Text,
    }])
    .expect("engine opens");
    let mut after: Option<String> = None;
    for counter in 1..=size / 64 {
        let id = format!("actor:{counter}");
        engine
            .deliver(&Group {
                lineage: [0; 32],
                id: id.clone(),
                actor_id: "actor".to_owned(),
                counter: counter.to_string(),
                dependency_group_ids: (counter > 1)
                    .then(|| format!("actor:{}", counter - 1))
                    .into_iter()
                    .collect(),
                context_root: None,
                witness: merge::witness::Witness::default(),
                operations: vec![Operation::TextInsert {
                    id: format!("{id}:0"),
                    container_id: "text".to_owned(),
                    after_scalar_id: after.take(),
                    text: "x".repeat(64),
                }],
            })
            .expect("insert delivers");
        after = Some(format!("{id}:0/63"));
    }
    engine
}

/// Opening a paged text and reading one page of 64 scalars — at its start or its middle — reads a
/// constant number of pages and bytes, whatever the text's length.
#[test]
#[cfg_attr(debug_assertions, ignore = "release cost gate")]
fn opening_a_paged_text_and_reading_a_page_costs_the_page() {
    let mut rows = Vec::new();
    for size in [4_096, 102_400] {
        let engine = long_text(size);
        let mut pages = HashMap::default();
        let root = project(&engine, "text", &mut pages);
        for start in [0, size / 2] {
            let store = Counted {
                pages: &pages,
                reads: Cell::new(0),
                bytes: Cell::new(0),
            };
            let page = root
                .scalars(&store, start)
                .take(64)
                .collect::<Result<Vec<_>, _>>()
                .expect("projection reads");
            assert_eq!(page.len(), 64);
            let read = engine
                .materialized()
                .text_scalars("text", start)
                .expect("text is active")
                .take(64)
                .collect::<Vec<_>>();
            assert_eq!(page, read);
            eprintln!(
                "TEXT_PAGES N={size} start={start} pages={} bytes={} root_children={}",
                store.reads.get(),
                store.bytes.get(),
                root.interiors()
            );
            rows.push((size, start, store.reads.get(), store.bytes.get()));
        }
    }
    for (size, start, reads, bytes) in &rows {
        assert!(*reads <= 4, "N={size} start={start}: {reads} pages");
        let (_, _, _, small) = rows[usize::from(*start != 0)];
        // An interior page holds at most `MOST` chunk entries, so a longer text's page read
        // costs at most one full interior more than a short one's.
        assert!(
            *bytes <= small + storage::testkit::field::INTERIOR_ENTRIES * 160,
            "N={size} start={start}: {bytes} bytes vs {small}"
        );
    }
}

/// A page that does not hash to the digest its parent names is refused, and nothing of it is
/// served.
#[test]
fn a_corrupt_page_is_refused_not_served() {
    let engine = long_text(1_024);
    let mut pages = HashMap::default();
    let root = project(&engine, "text", &mut pages);
    let leaf = pages
        .iter()
        .find(|(_, bytes)| bytes.contains(&b'x'))
        .map(|(digest, _)| *digest)
        .expect("a leaf page");
    let bytes = pages.get_mut(&leaf).expect("leaf");
    let at = bytes
        .iter()
        .position(|byte| *byte == b'x')
        .expect("a scalar");
    bytes[at] = b'y';
    let read = root.scalars(&pages, 0).collect::<Result<Vec<_>, _>>();
    assert!(read.is_err_and(|error| error.to_string().contains("does not hash")));
}

/// Scalars of two insertions never share a run, even at consecutive offsets, and an insertion's
/// scalars at offsets that skip one start a run again.
#[test]
fn a_run_holds_one_insertion_s_consecutive_offsets() {
    let scalar = |id: &str, value: char| MaterializedTextScalar {
        scalar_id: id.to_owned(),
        production_scalar_id: None,
        value,
        marks: Vec::new(),
    };
    for (ids, runs) in [
        (vec!["x/0", "x/1", "x/2"], 1),
        (vec!["x/0", "y/1"], 2),
        (vec!["x/0", "x/2"], 2),
        (vec!["x/1", "y/0", "y/1"], 2),
    ] {
        let scalars: Vec<_> = ids.iter().map(|id| scalar(id, 'a')).collect();
        assert_eq!(page_runs(&scalars).expect("a leaf's runs"), runs, "{ids:?}");
        assert_eq!(maximal_runs(&scalars), runs, "{ids:?}");
    }
}
