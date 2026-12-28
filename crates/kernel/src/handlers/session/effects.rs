//! docs/spec/runtime/dispatch.yaml, Run, Fetched

use std::fmt::Write as _;

use storage::{
    FileMetadata, FileState, JobCompletion, ScheduledFunctionKind, ScheduledJob, StorageError,
};
use value::{Object, Value};

use super::{Fault, Session, authored, fault, invalid, text, unsupported};
use crate::handlers::ids::filing;
use crate::handlers::meter::{FILES, JOBS};
use crate::handlers::registry::{Placement, canonical};
use crate::sealer::Unread;

/// docs/spec/mutations/nested.yaml, Staged
pub(crate) const NOT_LOCAL: &str =
    "is not a local function: a local function schedules local functions.";

/// docs/spec/runtime/dispatch.yaml, Located; docs/spec/files/reads.yaml, Uninstalled
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn pending_file(storage_id: &str) -> Fault {
    authored(StorageError::Unheld(format!("file {storage_id}")))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unfound(storage_id: &str) -> Fault {
    invalid(&format!("File {storage_id} not found"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unexported(error: &std::io::Error) -> Fault {
    fault("EMBEDDED_STORAGE", &format!("file export failed: {error}"))
}

/// docs/spec/files/storage.yaml, Local
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn unshared(storage_id: &str) -> Fault {
    unsupported(&value::Reach::replicated(&format!(
        "local file {storage_id}"
    )))
}

/// docs/spec/files/storage.yaml, Local
#[cold]
#[optimize(size)]
#[inline(never)]
fn undeletable(storage_id: &str) -> Fault {
    unsupported(&format!(
        "Local functions cannot delete replicated file {storage_id}."
    ))
}

/// docs/spec/runtime/dispatch.yaml, Located
fn uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

impl Session<'_, '_> {
    /// docs/spec/mutations/scheduler.yaml, Named
    fn kind_of(&self, name: &str) -> Result<ScheduledFunctionKind, Fault> {
        let registry = &self.env.registry;
        let path = canonical(name);
        let (kind, placement) = match registry.get(path) {
            Some(function) => (function.kind, Some(function.placement)),
            None => (
                registry
                    .hosted(path)
                    .ok_or_else(|| crate::handlers::missing(name))?,
                None,
            ),
        };
        // docs/spec/mutations/nested.yaml, Staged
        let from_local = self.state.device();
        let to_local = placement == Some(Placement::Local);
        let refusal = match (from_local, to_local, kind) {
            (false, true, _) => "is a local function and cannot be scheduled.",
            (true, false, _) => NOT_LOCAL,
            (_, _, runtime::Kind::Query) => "cannot be scheduled locally.",
            (_, _, runtime::Kind::Mutation) => return Ok(ScheduledFunctionKind::Mutation),
            (_, _, runtime::Kind::Action) => return Ok(ScheduledFunctionKind::Action),
        };
        Err(fault(
            "EMBEDDED_INVALID_ARGUMENT",
            &format!("{name} {refusal}"),
        ))
    }

    #[inline(never)]
    pub(super) fn schedule(&mut self, argument: &Value) -> Result<Value, Fault> {
        let name = text(argument, "name")
            .ok_or_else(|| unsupported("A scheduled function is named by its path."))?;
        let kind = self.kind_of(name)?;
        let Some(Value::Float64(ts)) = argument.get("ts") else {
            return Err(invalid(
                "The invoke time must be a Date or a finite timestamp",
            ));
        };
        let args = match argument.get("args") {
            Some(args @ Value::Object(_)) => args.clone(),
            _ => Value::Object(Object::new()),
        };
        let now = self.env.now.now_ms();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "docs/spec/mutations/scheduler.yaml, Named"
        )]
        let due = (ts * 1000.0).trunc() as i64;
        let job = ScheduledJob::pending(
            (self.env.ids)
                .fresh(self.env.store, "_scheduled_functions")
                .map_err(authored)?,
            (kind, name),
            args,
            (due, now),
        );
        let caller = self.state.frames.last().map_or(name, |frame| &frame.name);
        self.state
            .meter
            .schedule(caller, canonical(name), &job.job_id, &job.args)
            .map_err(authored)?;
        let (id, created) = (job.job_id.clone(), job.created_time);
        self.state.log.schedules.place(&id, created, job);
        Ok(Value::String(id))
    }

    /// docs/spec/mutations/scheduler.yaml, Cancel
    #[inline(never)]
    pub(super) fn cancel(&mut self, argument: &Value) -> Result<Value, Fault> {
        let aim = super::read::Aim::decode(argument, "cancel_job", "cancel names a job")?;
        if self.writing() && self.state.job.as_deref() == Some(aim.id) {
            return Err(invalid("A mutation cannot cancel itself"));
        }
        let store = self.env.store;
        let job = store.ids().resolve(JOBS, aim.row).map_err(authored)?;
        self.state.meter.point(JOBS, job.id()).map_err(authored)?;
        let completion = JobCompletion {
            job_id: aim.id.to_owned(),
            now_ms: self.env.now.now_ms(),
        };
        self.state.log.cancels.push(aim.id, completion);
        Ok(Value::Null)
    }

    /// docs/spec/files/storage.yaml, Local
    pub(crate) fn hidden(&self, file: &FileMetadata) -> bool {
        !self.state.device() && file.state == FileState::Local
    }

    /// docs/spec/files/storage.yaml, Local
    pub(crate) fn readable(&self, file: &FileMetadata) -> Result<(), Fault> {
        if self.hidden(file) {
            Err(unshared(&file.storage_id))
        } else {
            Ok(())
        }
    }

    pub(crate) fn stored(&self, storage_id: &str) -> Option<&(FileMetadata, Vec<u8>)> {
        self.log()?.files.get(storage_id)
    }

    /// docs/spec/files/storage.yaml, Delete
    pub(crate) fn deleted(&self, storage_id: &str) -> bool {
        self.log()
            .is_some_and(|log| log.deletes.contains(storage_id))
    }

    fn unstore(&mut self, storage_id: &str) {
        let deletes = &mut self.state.log.deletes;
        deletes.push(storage_id, storage_id.to_owned());
    }

    /// docs/spec/runtime/dispatch.yaml, Located, Fetched
    fn local_file(&self, storage_id: &str) -> Result<String, Fault> {
        filing(self.env.store, storage_id).map_err(authored)
    }

    fn file_metadata_of(&mut self, storage_id: &str) -> Result<Option<FileMetadata>, Fault> {
        if let Some(metadata) = self.stored(storage_id).map(|(held, _)| held.clone()) {
            self.state
                .meter
                .point(FILES, storage_id)
                .map_err(authored)?;
            return Ok((!self.deleted(storage_id)).then_some(metadata));
        }
        let local = self.local_file(storage_id)?;
        self.state.meter.point(FILES, &local).map_err(authored)?;
        self.observe(|tracker| {
            tracker.doc("_storage", &local);
            if local != storage_id {
                tracker.doc("_storage", storage_id);
            }
        });
        if self.deleted(&local) {
            return Ok(None);
        }
        let metadata = self.env.store.files().read(&local).map_err(authored)?;
        match &metadata {
            Some(file) => self.readable(file)?,
            None => self.unfiled(&local, storage_id)?,
        }
        Ok(metadata)
    }

    /// docs/spec/files/reads.yaml, Uninstalled; docs/spec/queries/watches.yaml, Named
    pub(crate) fn unfiled(&mut self, local: &str, storage_id: &str) -> Result<(), Fault> {
        if self.deleted(local) || gone(self.env.store, value::RowId::decode(local))? {
            return Ok(());
        }
        self.state.reads.tracker.unfiled = true;
        self.state.reads.tracker.read_point(false, local);
        self.withhold(FILES, storage_id)
    }

    /// docs/spec/files/reads.yaml, Uninstalled
    fn installed(&mut self, storage_id: &str) -> Result<Option<FileMetadata>, Fault> {
        let Some(metadata) = self.file_metadata_of(storage_id)? else {
            return Ok(None);
        };
        match metadata.state {
            FileState::Held { .. } | FileState::Own { .. } | FileState::Local => Ok(Some(metadata)),
            FileState::Awaited { .. } => {
                self.state.reads.tracker.waiting = true;
                Err(pending_file(storage_id))
            }
            FileState::Described => self
                .unfiled(&metadata.storage_id, storage_id)
                .map(|()| None),
        }
    }

    #[inline(never)]
    pub(super) fn file_url(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        let Some(metadata) = self.installed(storage_id)? else {
            return Ok(Value::Null);
        };
        if !metadata.sealed() {
            return self.opened_url(storage_id, &metadata);
        }
        if let Some(answered) = self.env.served.get(&metadata.storage_id) {
            return answered.clone();
        }
        let answered = self.opened_url(storage_id, &metadata);
        self.env
            .served
            .insert(metadata.storage_id, answered.clone());
        answered
    }

    /// docs/spec/fields/sealed.yaml, Served
    fn opened_url(&mut self, storage_id: &str, metadata: &FileMetadata) -> Result<Value, Fault> {
        match self.env.sealer.opening(self.env.store, metadata) {
            Ok(opening) => device_url(self.env.store, self.env.urls.directory(), metadata, opening),
            Err(Unread::Unloaded) => {
                self.state.reads.tracker.waiting = true;
                Err(pending_file(storage_id))
            }
            Err(Unread::Refused(failure)) => Err(Box::new(failure)),
        }
    }

    #[inline(never)]
    pub(super) fn file_metadata(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        let Some(metadata) = self.file_metadata_of(storage_id)? else {
            return Ok(Value::Null);
        };
        let mut out = Object::from([
            ("storageId", Value::String(metadata.storage_id)),
            ("sha256", Value::String(metadata.sha256)),
            ("size", Value::Float64(metadata.size as f64)),
        ]);
        let content_type = metadata.content_type.map(Value::String);
        out.extend(content_type.map(|held| ("contentType", held)));
        Ok(Value::Object(out))
    }

    /// docs/spec/files/storage.yaml, Delete
    pub(super) fn file_delete(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = self.deletable(argument)?;
        self.unstore(&storage_id);
        Ok(Value::Null)
    }

    /// docs/spec/files/storage.yaml, Delete
    #[inline(never)]
    pub(crate) fn deletable(&mut self, argument: &Value) -> Result<String, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        if self.stored(storage_id).is_some() {
            self.state
                .meter
                .point(FILES, storage_id)
                .map_err(authored)?;
            if self.deleted(storage_id) {
                return Err(unfound(storage_id));
            }
            return Ok(storage_id.to_owned());
        }
        if value::RowId::decode(storage_id).is_none() && !uuid(storage_id) {
            return Err(invalid(&format!(
                "Invalid argument `storageId` for `storage.delete`: Invalid storage ID: \"{storage_id}\". Storage ID should be an\n                    Id of '_storage' table, or a UUID string."
            )));
        }
        let local = self.local_file(storage_id)?;
        self.state.meter.point(FILES, &local).map_err(authored)?;
        let deleted = self.deleted(&local);
        let held = self.env.store.files().read(&local).map_err(authored)?;
        let Some(held) = held.filter(|_| !deleted) else {
            self.unfiled(&local, storage_id)?;
            return Err(unfound(storage_id));
        };
        self.readable(&held)?;
        // docs/spec/files/storage.yaml, Local
        if self.state.device() && held.state != FileState::Local {
            return Err(undeletable(storage_id));
        }
        Ok(local)
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched; docs/spec/files/storage.yaml, Stored
    #[inline(never)]
    pub(super) fn file_store(&mut self, argument: &Value) -> Result<Value, Fault> {
        let Some(Value::Bytes(bytes)) = argument.get("bytes") else {
            return Err(invalid("store() expects a Blob."));
        };
        let mut hasher = value::Hasher::new(value::Domain::FILE);
        hasher.fixed(bytes);
        let sha256 = hasher.finish();
        if let Some(expected) = text(argument, "sha256") {
            let actual = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, sha256);
            if expected != actual {
                return Err(invalid(&format!(
                    "Sha256 mismatch. Expected: {expected} Actual: {actual}"
                )));
            }
        }
        self.state.meter.stored(bytes.len()).map_err(authored)?;
        let mut bits = [0; 16];
        bits.copy_from_slice(&self.env.entropy.read()[..16]);
        let storage_id = value::Minted {
            table: "_storage",
            bits,
        }
        .text();
        let now = self.env.now.now_ms();
        let metadata = FileMetadata {
            storage_id: storage_id.clone(),
            sha256: value::Hex::encode(&sha256),
            size: i64::try_from(bytes.len()).unwrap_or(i64::MAX),
            content_type: text(argument, "contentType")
                .filter(|held| !held.is_empty())
                .map(str::to_owned),
            created_time: Some(now),
            updated_time: now,
            state: if self.state.device() {
                FileState::Local
            } else {
                FileState::Own {
                    seal: storage::FileSeal::Plain,
                }
            },
        };
        let stored = self.state.log.files.len();
        let ordinal = u32::try_from(stored).unwrap_or(u32::MAX);
        let frame = self.state.frame();
        self.state.log.stored.push(storage::push::File {
            ordinal,
            storage_id: storage_id.clone(),
            frame,
        });
        let files = &mut self.state.log.files;
        files.place(&storage_id, now, (metadata, bytes.clone()));
        Ok(Value::String(storage_id))
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched
    #[inline(never)]
    pub(super) fn file_get(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        if let Some((metadata, bytes)) = self.stored(storage_id) {
            if self.deleted(storage_id) {
                return Ok(Value::Null);
            }
            return Ok(blob(bytes.len() as u64, metadata.content_type.clone()));
        }
        let Some(metadata) = self.installed(storage_id)? else {
            return Ok(Value::Null);
        };
        if !self.state.reads.fetched.contains(&metadata.storage_id) {
            let size = usize::try_from(metadata.size).unwrap_or(usize::MAX);
            self.state.meter.fetched(size).map_err(authored)?;
            self.state.reads.fetched.insert(metadata.storage_id.clone());
        }
        file_blob(self.env.store, &metadata)
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched
    #[inline(never)]
    pub(super) fn file_chunk(&mut self, argument: &Value) -> Result<Value, Fault> {
        let storage_id = text(argument, "storageId").unwrap_or("");
        let index = chunk_index(argument)?;
        if let Some((_, bytes)) = self.stored(storage_id) {
            let from = index.saturating_mul(storage::CHUNK_BYTES);
            return Ok(bytes.get(from..).map_or(Value::Null, |rest| {
                Value::Bytes(rest[..rest.len().min(storage::CHUNK_BYTES)].to_vec())
            }));
        }
        let local = self.local_file(storage_id)?;
        match self.env.store.files().read(&local).map_err(authored)? {
            Some(metadata) if metadata.held() => {
                self.readable(&metadata)?;
                file_chunk(self.env.store, &metadata, index)
            }
            _ => Ok(Value::Null),
        }
    }

    /// docs/spec/files/storage.yaml, Url
    #[inline(never)]
    pub(super) fn upload_url(&mut self) -> Value {
        let token = self.env.urls.token(
            self.env.entropy,
            (&self.state.caller.partition, self.state.placement),
            self.env.now,
        );
        self.state.log.uploads += 1;
        Value::String(format!(
            "http://convex-embedded.local/__convex_embedded/upload/{token}"
        ))
    }
}

/// docs/spec/runtime/dispatch.yaml, Fetched
fn blob(size: u64, content_type: Option<String>) -> Value {
    Value::Object(Object::from([
        ("size", Value::Float64(size as f64)),
        ("chunk", Value::Float64(storage::CHUNK_BYTES as f64)),
        (
            "contentType",
            content_type.map_or(Value::Null, Value::String),
        ),
    ]))
}

/// docs/spec/runtime/dispatch.yaml, Fetched
pub(crate) fn file_blob(
    store: &storage::Step<'_>,
    metadata: &FileMetadata,
) -> Result<Value, Fault> {
    Ok(
        match store.files().body(&metadata.sha256).map_err(authored)? {
            Some(body) => blob(body.size, metadata.content_type.clone()),
            None => Value::Null,
        },
    )
}

/// docs/spec/runtime/dispatch.yaml, Fetched
pub(crate) fn file_chunk(
    store: &storage::Step<'_>,
    metadata: &FileMetadata,
    index: usize,
) -> Result<Value, Fault> {
    let Some(body) = store.files().body(&metadata.sha256).map_err(authored)? else {
        return Ok(Value::Null);
    };
    let Ok(index) = u32::try_from(index) else {
        return Ok(Value::Null);
    };
    let mut bytes = Vec::with_capacity(body.chunk);
    Ok(
        if store
            .files()
            .read_chunk(body.content, index, &mut bytes, &mut |_, _| {})
            .map_err(authored)?
        {
            Value::Bytes(bytes)
        } else {
            Value::Null
        },
    )
}

/// docs/spec/runtime/dispatch.yaml, Fetched
pub(crate) fn chunk_index(argument: &Value) -> Result<usize, Fault> {
    match argument.get("index") {
        Some(Value::Float64(index)) if index.fract() == 0.0 && *index >= 0.0 => Ok(*index as usize),
        _ => Err(fault(
            "EMBEDDED_INVARIANT",
            "a file chunk read names no chunk",
        )),
    }
}

/// docs/spec/files/reads.yaml, Uninstalled
pub(crate) fn gone(
    store: &storage::Step<'_>,
    row: Option<value::RowId<'_>>,
) -> Result<bool, Fault> {
    let Some(row) = row else {
        return Ok(false);
    };
    let mapping = store.ids().mapping("_storage", row).map_err(authored)?;
    Ok(mapping.is_some_and(|map| matches!(map.mapping, storage::IdMappingContent::Deleted { .. })))
}

/// docs/spec/files/reads.yaml, Local
pub(crate) fn device_url(
    store: &storage::Step<'_>,
    directory: Option<&str>,
    metadata: &FileMetadata,
    opening: Option<crate::sealer::Plain>,
) -> Result<Value, Fault> {
    match directory {
        Some(directory) => exported(store, directory, metadata, opening),
        None => Ok(Value::String(format!(
            "http://convex-embedded.local/__convex_embedded/file/{}",
            metadata.storage_id
        ))),
    }
}

/// docs/spec/runtime/dispatch.yaml, Fetched; docs/spec/files/reads.yaml, Local
fn exported(
    store: &storage::Step<'_>,
    directory: &str,
    metadata: &FileMetadata,
    opening: Option<crate::sealer::Plain>,
) -> Result<Value, Fault> {
    let path = std::path::Path::new(directory).join(&metadata.sha256);
    if !path.exists() && !export(store, directory, &path, metadata, opening)? {
        return Ok(Value::Null);
    }
    let mut url = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'.' | b'_' | b'~') {
            url.push(char::from(byte));
        } else {
            #[expect(
                clippy::unused_result_ok,
                reason = "docs/spec/runtime/dispatch.yaml, Fetched"
            )]
            write!(url, "%{byte:02X}").ok();
        }
    }
    Ok(Value::String(url))
}

/// docs/spec/runtime/dispatch.yaml, Fetched; docs/spec/files/reads.yaml, Local
fn export(
    store: &storage::Step<'_>,
    directory: &str,
    path: &std::path::Path,
    metadata: &FileMetadata,
    opening: Option<crate::sealer::Plain>,
) -> Result<bool, Fault> {
    let Some(body) = store.files().body(&metadata.sha256).map_err(authored)? else {
        return Ok(false);
    };
    std::fs::create_dir_all(directory).map_err(|error| unexported(&error))?;
    let partial = path.with_extension("partial");
    let chunks = |size: u64| size.div_ceil(body.chunk.max(1) as u64);
    let whole = if let Some(mut opening) = opening {
        write_chunks(&partial, chunks(opening.size()), 0, &mut |index, out| {
            opening.read(store, index, out)
        })
    } else {
        write_chunks(
            &partial,
            chunks(body.size),
            storage::CHUNK_ROOM,
            &mut |index, out| {
                out.resize(storage::CHUNK_ROOM, 0);
                store
                    .files()
                    .read_chunk(body.content, index, out, &mut |_, _| {})
            },
        )
    };
    if !matches!(whole, Ok(true)) {
        #[expect(
            clippy::unused_result_ok,
            reason = "docs/spec/runtime/dispatch.yaml, Fetched"
        )]
        std::fs::remove_file(&partial).ok();
        return whole;
    }
    std::fs::rename(&partial, path).map_err(|error| unexported(&error))?;
    Ok(true)
}

/// docs/spec/runtime/dispatch.yaml, Fetched
type Chunks<'a> = dyn FnMut(u32, &mut Vec<u8>) -> Result<bool, StorageError> + 'a;

/// docs/spec/runtime/dispatch.yaml, Fetched
fn write_chunks(
    path: &std::path::Path,
    chunks: u64,
    skip: usize,
    read: &mut Chunks<'_>,
) -> Result<bool, Fault> {
    let mut file = std::fs::File::create(path).map_err(|error| unexported(&error))?;
    let mut out = Vec::new();
    for index in 0..chunks {
        let index = u32::try_from(index)
            .map_err(|_| fault("EMBEDDED_INVARIANT", "a file of too many chunks"))?;
        out.clear();
        if !read(index, &mut out).map_err(authored)? {
            return Ok(false);
        }
        std::io::Write::write_all(&mut file, out.get(skip..).unwrap_or_default())
            .map_err(|error| unexported(&error))?;
    }
    Ok(true)
}
