use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::record::{Record, Values};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub(crate) enum OriginKind {
    RoomRow = 14,
    QueuedRuntimes = 17,
    /// docs/spec/sync/peers.yaml, Headed
    PushFrames = 20,
    /// docs/spec/mutations/revisions.yaml, Archive
    /// docs/spec/sync/peers.yaml, Headed
    PushRooms = 26,
}

impl OriginKind {
    pub(crate) const ALL: [Self; 4] = [
        Self::RoomRow,
        Self::QueuedRuntimes,
        Self::PushFrames,
        Self::PushRooms,
    ];

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(crate) const fn pushed(self) -> bool {
        matches!(self, Self::PushRooms)
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(crate) const fn roomed(self) -> bool {
        matches!(self, Self::PushFrames)
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(crate) fn pushes(kind: i64) -> bool {
        Self::decode(kind).is_ok_and(Self::pushed)
    }

    pub(crate) fn decode(value: i64) -> Result<Self, StorageError> {
        match value {
            14 => Ok(Self::RoomRow),
            17 => Ok(Self::QueuedRuntimes),
            20 => Ok(Self::PushFrames),
            26 => Ok(Self::PushRooms),
            _ => Err(StorageError::corrupt(
                "an origin record",
                format!("unknown kind {value}"),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OriginRecord {
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Vec<u8>,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OriginCursor {
    pub identity_key: String,
    pub kind: i64,
    pub record_key: Vec<u8>,
}

impl OriginRecord {
    /// docs/spec/storage/migration.md, Units
    #[must_use]
    pub(crate) fn cursor(&self) -> OriginCursor {
        OriginCursor {
            identity_key: self.identity_key.clone(),
            kind: self.kind,
            record_key: self.record_key.clone(),
        }
    }
}

impl OriginCursor {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.identity_key)
            .int(self.kind)
            .bytes(&self.record_key)
            .into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let cursor = Self::read(&mut values)?;
        values.end()?;
        Ok(cursor)
    }

    pub(crate) fn read(values: &mut Values<'_>) -> Result<Self, StorageError> {
        Ok(Self {
            identity_key: values.text()?,
            kind: values.int()?,
            record_key: values.bytes()?.to_vec(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreContract {
    pub app_schema_hash: String,
    pub bootstrap_layout_hash: String,
    pub generation_layout_hash: String,
    pub origin_writer_hash: String,
}

impl StoreContract {
    pub(crate) fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.app_schema_hash)
            .text(&self.bootstrap_layout_hash)
            .text(&self.generation_layout_hash)
            .text(&self.origin_writer_hash)
            .into_bytes()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            app_schema_hash: values.text()?,
            bootstrap_layout_hash: values.text()?,
            generation_layout_hash: values.text()?,
            origin_writer_hash: values.text()?,
        })
    }
}

struct Layout {
    bootstrap: String,
    generation: String,
    origin_writer: String,
}

impl Layout {
    fn current() -> &'static Self {
        static CURRENT: Guarded<Option<&'static Layout>> = Guarded::new(None);
        let mut current = CURRENT.lock();
        if let Some(layout) = *current {
            return layout;
        }
        let layout: &'static Self = Box::leak(Box::new(Self {
            bootstrap: manifest_hash(&crate::keyspace::bootstrap::manifest()),
            generation: manifest_hash(&crate::keyspace::table::Table::generation_manifest()),
            origin_writer: manifest_hash(&origin_writer_manifest()),
        }));
        *current = Some(layout);
        layout
    }
}

impl StoreContract {
    #[must_use]
    pub(crate) fn for_schema(schema: &super::StoreSchema) -> Self {
        let layout = Layout::current();
        Self {
            app_schema_hash: schema.hash.clone(),
            bootstrap_layout_hash: layout.bootstrap.clone(),
            generation_layout_hash: layout.generation.clone(),
            origin_writer_hash: layout.origin_writer.clone(),
        }
    }

    #[must_use]
    pub(crate) fn has_exact_current_layout(&self) -> bool {
        let layout = Layout::current();
        self.bootstrap_layout_hash == layout.bootstrap
            && self.generation_layout_hash == layout.generation
            && self.origin_writer_hash == layout.origin_writer
    }

    #[must_use]
    pub(crate) fn has_same_candidate_identity(&self, other: &Self) -> bool {
        self.app_schema_hash == other.app_schema_hash
            && self.bootstrap_layout_hash == other.bootstrap_layout_hash
            && self.generation_layout_hash == other.generation_layout_hash
            && self.origin_writer_hash == other.origin_writer_hash
    }
}

#[derive(Debug, Clone)]
pub struct MigrationCandidate {
    pub active_generation: i64,
    pub candidate_generation: i64,
    pub cleanup_generation: Option<i64>,
    pub deleted_generations: Vec<i64>,
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MigrationStep {
    pub done: bool,
    pub records: usize,
}

fn origin_structural_encoding(kind: OriginKind) -> &'static str {
    match kind {
        OriginKind::RoomRow => "room-row-record",
        OriginKind::QueuedRuntimes => "queued-runtimes-record",
        OriginKind::PushFrames => "push-frames-record",
        OriginKind::PushRooms => "push-rooms-record",
    }
}

fn origin_writer_manifest() -> Vec<String> {
    OriginKind::ALL
        .into_iter()
        .map(|kind| {
            format!(
                "{}={}:{}",
                kind as i64,
                origin_structural_encoding(kind),
                if kind.pushed() {
                    "push"
                } else if kind.roomed() {
                    "room"
                } else {
                    "kind"
                }
            )
        })
        .collect()
}

fn manifest_hash(entries: &[String]) -> String {
    let mut record = Record::default().int(i64::try_from(entries.len()).unwrap_or(i64::MAX));
    for entry in entries {
        record = record.text(entry);
    }
    value::Hex::encode(&value::Domain::LAYOUT.hash(&record.into_bytes()))
}
