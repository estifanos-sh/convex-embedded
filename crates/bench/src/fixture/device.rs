//! One device: a real store at a path of its own, holding the harness's one text field, driven
//! through the field store's public receivers as the replication client drives it.

use std::collections::BTreeMap;

use sequence::{Answer, Edits, Kind, Writer};
use storage::{EmbeddedStore, Fed, Field, FieldAt, MergeFieldDef, MergeFieldKind, StoreSchema};
use storage::{IndexDef, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite};
use storage::{StorageError, TableDef, TablePlacement, Value};

use super::deployment::{Deployment, Intent};

pub(crate) const TABLE: &str = "notes";
pub(crate) const ROW: &str = "notes|row";
pub(crate) const FIELD: &str = "body";
pub(crate) const NAME: &[u8] = b"notes-row-body";

static TEXT: Kind = Kind::Text;
static RICH: Kind = Kind::Rich;

static RICHLY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Whether the harness's field is a text with marks (`RICH=1`, or `enrich`).
pub(crate) fn rich() -> bool {
    *RICHLY.get_or_init(|| std::env::var("RICH").is_ok_and(|rich| rich == "1"))
}

/// The harness's field is a text with marks, as `RICH=1` makes it: before anything asks `rich`.
pub(crate) fn enrich() {
    RICHLY.set(true).ok();
}

pub(crate) fn field() -> Field<'static> {
    Field::new(
        FieldAt::new(TABLE, ROW, FIELD),
        NAME,
        if rich() { &RICH } else { &TEXT },
    )
}

/// The harness's field in row `row` of its table, for a store holding several.
pub(crate) fn field_at(row: usize) -> Field<'static> {
    let id: &'static str = Box::leak(format!("{ROW}{row}").into_boxed_str());
    let name: &'static [u8] = Box::leak(
        format!("notes-row{row}-body")
            .into_bytes()
            .into_boxed_slice(),
    );
    Field::new(
        FieldAt::new(TABLE, id, FIELD),
        name,
        if rich() { &RICH } else { &TEXT },
    )
}

/// The deployment's empty text of the harness's kind.
pub(crate) fn text() -> sequence::v2::Text {
    if rich() {
        sequence::v2::Text::rich(0)
    } else {
        sequence::v2::Text::new(0)
    }
}

pub(crate) struct Device {
    pub(crate) path: String,
    /// The field the device's reads, writes and feeds go to.
    pub(crate) field: Field<'static>,
    pub(crate) store: EmbeddedStore,
    pub(crate) writer: Writer,
    /// What each record's handler did, by the device's counter.
    pub(crate) intents: BTreeMap<u64, Intent>,
    /// Records pushed and not yet seen in the feed.
    pub(crate) inflight: usize,
    /// Whether the deployment counts this device's pin in its floor.
    pub(crate) pinned: bool,
    /// What the device showed once each pending record's write was authored.
    pub(crate) shown: BTreeMap<u64, Value>,
    /// Every this many records, the deployment's run writes otherwise (a Head); none at 0.
    pub(crate) diverge: u64,
    /// Every this many records, the push answers merged and the deployment writes an empty Head.
    pub(crate) empty: u64,
}

pub(crate) fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![std::sync::Arc::new(TableDef {
            name: TABLE.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: vec![MergeFieldDef {
                field: FIELD.to_owned(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                shape: None,
                member: None,
            }],
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })],
    }
}

fn writer(store: &EmbeddedStore) -> Result<Writer, StorageError> {
    Ok(Writer::replica(&value::Hex::encode(&store.replica().id()?)))
}

impl Device {
    pub(crate) fn open(path: &str) -> Result<Self, StorageError> {
        let inputs = crate::fixture::inputs::Inputs::open(path)?;
        let store = EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)?;
        store.migration().prepare(&schema())?;
        let writer = writer(&store)?;
        store.fields().bind(writer)?;
        store.fields().hold(&field(), 0, Some([1; 16]))?;
        Ok(Self {
            path: path.to_owned(),
            field: field(),
            store,
            writer,
            intents: BTreeMap::new(),
            inflight: 0,
            pinned: true,
            shown: BTreeMap::new(),
            diverge: 0,
            empty: 0,
        })
    }

    /// A device whose field is the text of a row its table's search index holds, which a
    /// replicated mutation inserted.
    pub(crate) fn searched(path: &str) -> Result<Self, StorageError> {
        let inputs = crate::fixture::inputs::Inputs::open(path)?;
        let store = EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)?;
        let mut schema = schema();
        let mut table = (*schema.tables[0]).clone();
        table.search_indexes = vec![IndexDef {
            name: "search_body".to_owned(),
            fields: vec![FIELD.to_owned()],
            columns: None,
        }];
        schema.tables = vec![std::sync::Arc::new(table)];
        store.migration().prepare(&schema)?;
        let writer = writer(&store)?;
        store.fields().bind(writer)?;
        let row: &'static str = Box::leak(crate::fixture::minted(TABLE, 1).into_boxed_str());
        let field = Field::new(
            FieldAt::new(TABLE, row, FIELD),
            NAME,
            if rich() { &RICH } else { &TEXT },
        );
        store.fields().hold(&field, 0, Some([1; 16]))?;
        store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(value::Object::new())),
            call: None,
            push: Some(RunPush {
                mutation_id: "insert".to_owned(),
                function: "notes:insert".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
            }),
        })?;
        let insert = RunWrite::Insert {
            table: TABLE.to_owned(),
            id: row.to_owned(),
            root: true,
        };
        let room = RunRoom {
            read: usize::MAX,
            written: usize::MAX,
        };
        store
            .run()
            .write(&insert, room, &Value::Object(value::Object::new()).encode())?;
        store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
        Ok(Self {
            path: path.to_owned(),
            field,
            store,
            writer,
            intents: BTreeMap::new(),
            inflight: 0,
            pinned: true,
            shown: BTreeMap::new(),
            diverge: 0,
            empty: 0,
        })
    }

    /// A store another run wrote, opened as it stands.
    pub(crate) fn reopened(path: &str) -> Result<Self, StorageError> {
        let inputs = crate::fixture::inputs::Inputs::open(path)?;
        let store = EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)?;
        store.migration().prepare(&schema())?;
        let writer = writer(&store)?;
        Ok(Self {
            path: path.to_owned(),
            field: field(),
            store,
            writer,
            intents: BTreeMap::new(),
            inflight: 0,
            pinned: true,
            shown: BTreeMap::new(),
            diverge: 0,
            empty: 0,
        })
    }

    /// Hold the field in row `row` too, and send the device's work to it.
    pub(crate) fn add(&mut self, field: Field<'static>) -> Result<(), StorageError> {
        self.field = field;
        self.store.fields().hold(&self.field, 0, Some([1; 16]))?;
        Ok(())
    }

    /// The text the field renders.
    pub(crate) fn text(&self) -> Result<String, StorageError> {
        Ok(match self.value()? {
            Value::String(text) => text,
            Value::Object(fields) => match fields.get("text") {
                Some(Value::String(text)) => text.clone(),
                _ => String::new(),
            },
            _ => String::new(),
        })
    }

    pub(crate) fn value(&self) -> Result<Value, StorageError> {
        self.store.fields().read(&self.field)
    }

    pub(crate) fn seq(&self) -> Result<u64, StorageError> {
        self.store.fields().seq(&self.field)
    }

    /// The handler's write: `intent` on the overlay, authored as the replica's next record.
    pub(crate) fn write(&mut self, mut intent: Intent) -> Result<bool, StorageError> {
        let shown = self.value()?;
        intent.seen = self.text()?;
        let written = intent.write(&shown);
        if written == shown {
            return Ok(false);
        }
        let counter = self.store.fields().replica()?.next;
        self.store
            .fields()
            .author(counter, &format!("m:{counter}"), &[(self.field, written)])?;
        self.intents.insert(counter, intent);
        self.shown.insert(counter, self.value()?);
        Ok(true)
    }

    /// The pin this replica holds the field at: the lowest floor of an unresolved record of it,
    /// else the seq it holds.
    pub(crate) fn pin(&self) -> Result<u64, StorageError> {
        let seq = self.seq()?;
        Ok(self
            .store
            .fields()
            .records()?
            .iter()
            .filter_map(|held| held.floors.first().copied())
            .min()
            .unwrap_or(seq))
    }

    /// Push up to `room` held records, each answered as the deployment settles it.
    pub(crate) fn push(
        &mut self,
        deployment: &mut Deployment,
        room: usize,
    ) -> Result<usize, StorageError> {
        let replica = self.store.fields().replica()?;
        let batch: Vec<_> = self
            .store
            .fields()
            .batch(0, room)?
            .into_iter()
            .filter(|held| !held.answered)
            .collect();
        let floors: BTreeMap<u64, u64> = batch
            .iter()
            .filter_map(|held| Some((held.record.counter, *held.floors.first()?)))
            .collect();
        let mut sent = 0;
        for held in batch.into_iter().take(room) {
            let record = held.record;
            self.store.fields().send(&[&record])?;
            let Some(write) = record.fields.first() else {
                self.store.fields().settle(&Answer::Merge {
                    counter: record.counter,
                })?;
                continue;
            };
            let mut intent = self
                .intents
                .get(&record.counter)
                .cloned()
                .unwrap_or_default();
            intent.diverge = self.diverge > 0 && record.counter % self.diverge == 0;
            intent.empty = self.empty > 0 && record.counter % self.empty == 0;
            let wire = record.counter - replica.base;
            let answer = deployment.push(
                self.writer,
                wire,
                (
                    write.base,
                    floors.get(&record.counter).copied().unwrap_or(write.base),
                ),
                record.clock,
                match &write.edits {
                    Edits::Resolved(edits) => edits,
                    Edits::Positional { .. } => &[],
                },
                &intent,
                self.pinned,
            );
            let local = match answer {
                Answer::Merge { .. } => Answer::Merge {
                    counter: record.counter,
                },
                _ => Answer::Head {
                    counter: record.counter,
                },
            };
            self.store.fields().settle(&local)?;
            sent += 1;
        }
        self.inflight += sent;
        let pin = self.pin()?;
        deployment.pin(self.writer, pin, self.pinned);
        Ok(sent)
    }

    /// One feed page of at most `page` entries past the seq the device holds.
    pub(crate) fn feed(
        &mut self,
        deployment: &mut Deployment,
        page: usize,
    ) -> Result<Fed, StorageError> {
        let seq = usize::try_from(self.seq()?).unwrap_or(usize::MAX);
        let end = (seq + page).min(deployment.log.len());
        if seq >= end {
            return Ok(Fed::Applied {
                seq: seq as u64,
                own: Vec::new(),
                archived: storage::AuthoritativeApplyResult::default(),
                moved: false,
                reprinted: Vec::new(),
            });
        }
        let entries = &deployment.log[seq..end];
        let heads: BTreeMap<u64, sequence::Own> = entries
            .iter()
            .filter_map(|entry| {
                deployment
                    .heads
                    .get(&entry.seq)
                    .map(|own| (entry.seq, own.clone()))
            })
            .collect();
        let fed = self
            .store
            .fields()
            .answer(&self.field, entries, &heads, None, None, None)?;
        if let Fed::Applied { own, .. } = &fed {
            self.inflight = self.inflight.saturating_sub(own.len());
            let pin = self.pin()?;
            deployment.pin(self.writer, pin, self.pinned);
        }
        Ok(fed)
    }

    /// A snapshot of the deployment's head installed, in two answer pages.
    pub(crate) fn snapshot(
        &mut self,
        deployment: &mut Deployment,
        answer: &[u8],
    ) -> Result<bool, StorageError> {
        let (seq, pages, tops, root, held) = deployment.snapshot(self.writer);
        let half = pages.len() / 2;
        let first = self.store.fields().stage(
            &self.field,
            answer,
            seq,
            &pages[..half],
            None,
            &[],
            None,
            None,
        )?;
        if first.is_err() {
            return Ok(false);
        }
        let staged = self.store.fields().stage(
            &self.field,
            answer,
            seq,
            &pages[half..],
            Some((root, &tops)),
            &held,
            None,
            None,
        )?;
        match staged {
            Ok(Some(placed)) => {
                self.inflight = self.inflight.saturating_sub(placed.len());
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}
