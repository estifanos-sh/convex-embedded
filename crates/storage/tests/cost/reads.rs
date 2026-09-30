//! Every text read the device store answers costs what it returns (AGENTS.md, "Read cost laws"):
//! a drawn round written as one region and as ten (`merge::testkit::Regions`), committed
//! group by group into a root text field, and read in
//! its last region right after a keystroke. The store's resolution, tokens, cursors and page
//! assembly may cost a logarithmic factor more at ten times the history, never the history.

use hegel::{generators as gs, tuples, Hegel, TestCase};
use merge::decode_group;
use merge::engine::MaterializedPositionAnchor;
use merge::protocol::ContainerKind;
use merge::testkit::{Region, RegionStep, Regions, REGION_BASE};
use merge::token::{PositionAffinity, PositionKind};
use serde_json::{json, Value};
use storage::{
    ColValue, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldDef,
    MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation, MutationCall, RowKey,
    StoreSchema, TableDef, TablePlacement, WriteBatch,
};

use crate::support::terminal_options;
use crate::HEAP;

struct Written {
    store: EmbeddedStore,
    regions: Regions,
    /// The text's address in a read request.
    address: Value,
}

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    let field = |name: &str, kind| MergeFieldDef {
        field: name.to_owned(),
        kind,
        optional: false,
        projection: None,
        member: None,
        shape: None,
    };
    store
        .setup(&StoreSchema {
            hash: "c".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![field("body", MergeFieldKind::Text)],
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "n1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "notes".to_owned(),
                    id: "n1".to_owned(),
                    data: storage::testkit::data(r#"{"body":""}"#),
                    cols: Vec::<(String, ColValue)>::new(),
                    creation_time: 1.0,
                }],
                ..WriteBatch::default()
            },
            &terminal_options(call("seed"), "null", true, None),
        )
        .expect("row");
    store
}

fn call(mutation_id: &str) -> MutationCall {
    MutationCall {
        args: "{}".to_owned(),
        mutation_id: mutation_id.to_owned(),
        name: "notes:apply".to_owned(),
    }
}

fn commit(store: &EmbeddedStore, frame: &[u8], mutation_id: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "n1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: frame.to_vec(),
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(call(mutation_id), "null", true, None),
        )
        .expect("a written frame commits");
}

fn read(written: &Written, address: &Value, method: &str, args: &Value) -> Value {
    let result = written
        .store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "n1", "body"),
            MergeMaterializedReadRequest::from_json(
                &json!({"address": address, "method": method, "args": args}).to_string(),
            )
            .expect("request"),
        )
        .expect("read");
    serde_json::from_str(&result.into_json()).expect("json")
}

impl Written {
    fn new(rounds: usize, steps: &[RegionStep], name: &str) -> Self {
        let lineage = storage::testkit::final_lineage("notes", "hosted-n1", "body");
        let regions = Regions::written(ContainerKind::Text, lineage, rounds, steps);
        let store = store(name);
        for (index, frame) in regions.frames().iter().enumerate() {
            commit(&store, frame, &format!("write-{index}"));
        }
        Self {
            store,
            regions,
            address: json!({"kind": "text"}),
        }
    }

    /// The visible rank `region` starts at, as a reader of the same frames places it, and the
    /// text's length.
    fn start(&self, region: &Region) -> (usize, usize) {
        let mut engine = Regions::engine(
            ContainerKind::Text,
            storage::testkit::final_lineage("notes", "hosted-n1", "body"),
        );
        for frame in self.regions.frames() {
            engine
                .deliver(&decode_group(frame).expect("a frame decodes"))
                .expect("a frame delivers");
        }
        let first = Regions::name(region.first());
        let container = self.regions.container();
        let start = engine
            .materialized()
            .position_index(
                &container,
                None,
                PositionKind::Text,
                PositionAffinity::Right,
                MaterializedPositionAnchor::Scalar(&first),
            )
            .expect("placed")
            .expect("text");
        let length = engine.materialized().text_length(&container).expect("text");
        (start, length)
    }

    /// Each read of region `region` by name, with the bytes and blocks it allocated, each after
    /// its own keystroke so no cache an earlier read built answers it.
    fn reads(&mut self, region: usize, at: u8) -> Vec<(&'static str, (u64, u64))> {
        let (start, length) = self.start(&self.regions.regions()[region]);
        let index = (start + usize::from(at) * REGION_BASE / 512).min(length.saturating_sub(32));
        ["capture", "page", "range"]
            .into_iter()
            .map(|name| {
                let frame = self.regions.keystroke(region);
                commit(&self.store, &frame, &format!("key-{name}"));
                let (usage, _) = HEAP.measure(|| self.read(name, index, (index + 32).min(length)));
                (name, (usage.allocated, usage.blocks))
            })
            .collect()
    }

    fn capture(&self, index: usize) -> Value {
        read(
            self,
            &self.address,
            "position.capture",
            &json!({"index": index.to_string(), "affinity": "right"}),
        )
    }

    /// The read `name`: a capture, a page from a captured position, or a range between two.
    fn read(&self, name: &str, index: usize, end: usize) -> Value {
        match name {
            "capture" => self.capture(index),
            "page" => read(
                self,
                &self.address,
                "list",
                &json!({"position": self.capture(index), "paginationOpts": {"numItems": 16, "cursor": null}}),
            ),
            _ => read(
                self,
                &self.address,
                "range",
                &json!({"from": self.capture(index), "to": self.capture(end)}),
            ),
        }
    }
}

fn steps(tc: &TestCase) -> Vec<RegionStep> {
    tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::booleans(),
        ))
        .max_size(8),
    )
}

#[test]
fn every_store_text_read_costs_its_output_not_ten_times_the_history() {
    Hegel::new(|tc: TestCase| {
        let steps = steps(&tc);
        let at = tc.draw(gs::integers::<u8>());
        let mut small = Written::new(1, &steps, "reads-1.db");
        let mut large = Written::new(10, &steps, "reads-10.db");
        let one = small.reads(0, at);
        let ten = large.reads(9, at);
        for ((name, (bytes, blocks)), (_, (grown_bytes, grown_blocks))) in one.iter().zip(&ten) {
            eprintln!("STORE_READ {name} x1={bytes}B/{blocks} x10={grown_bytes}B/{grown_blocks}");
            assert!(
                *grown_bytes <= bytes + bytes / 4 + 16 * 1024
                    && *grown_blocks <= blocks + blocks / 4 + 64,
                "{name} grew with the history: {bytes} B in {blocks} blocks, then \
                 {grown_bytes} B in {grown_blocks}"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(2)
            .derandomize(true)
            .database(None),
    )
    .run();
}
