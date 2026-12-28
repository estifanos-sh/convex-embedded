//! docs/spec/runtime/dispatch.yaml, Systems

use std::cmp::Ordering;
use std::collections::BTreeMap;

use base64::Engine as _;
use value::{Object, Value};

use super::{FileMetadata, FileState, ScheduledJob, ScheduledState, StorageError, Txn};
use crate::types::{ColValue, Order, OverlayRow, Range, Walk};

/// docs/spec/runtime/dispatch.yaml, Systems
#[derive(Debug, Clone, Copy)]
pub enum System {
    Files,
    Jobs,
}

impl System {
    #[must_use]
    pub fn decode(table: &str) -> Option<Self> {
        match table {
            "_storage" => Some(Self::Files),
            "_scheduled_functions" => Some(Self::Jobs),
            _ => None,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Files => "_storage",
            Self::Jobs => "_scheduled_jobs",
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
pub trait Staged {
    fn placed(&self) -> Option<&Placed>;
    /// docs/spec/runtime/dispatch.yaml, Systems
    fn row(&self, at: usize) -> Option<OverlayRow>;
    fn canceled(&self, job: &str) -> Option<i64>;
    fn hidden(&self, file: &str) -> bool;
    /// docs/spec/files/storage.yaml, Local
    fn local(&self) -> bool;
}

/// docs/spec/runtime/dispatch.yaml, Systems
#[derive(Default)]
pub struct Placed {
    created: BTreeMap<Vec<Vec<u8>>, usize>,
    ids: BTreeMap<Vec<Vec<u8>>, usize>,
    places: Vec<[Vec<Vec<u8>>; 2]>,
}

impl Placed {
    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/dispatch.yaml, Systems"
    )]
    pub fn push(&mut self, id: &str, created: i64) {
        let keys = [true, false].map(|timed| {
            let columns = columns(timed, created as f64, id);
            columns.iter().map(ColValue::encode_key).collect::<Vec<_>>()
        });
        let [by_time, by_id] = keys.clone();
        self.created.insert(by_time, self.places.len());
        self.ids.insert(by_id, self.places.len());
        self.places.push(keys);
    }

    pub fn truncate(&mut self, len: usize) {
        for [by_time, by_id] in self.places.drain(len.min(self.places.len())..) {
            self.created.remove(&by_time);
            self.ids.remove(&by_id);
        }
    }

    pub(super) fn keys(&self, created: bool) -> &BTreeMap<Vec<Vec<u8>>, usize> {
        if created { &self.created } else { &self.ids }
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
pub(super) fn columns(created: bool, time: f64, id: &str) -> Vec<ColValue> {
    let (time, id) = (ColValue::Real(time), ColValue::Text(id.to_owned()));
    if created {
        vec![time, id]
    } else {
        vec![id, time]
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
pub(super) struct Record {
    pub(super) time: Option<i64>,
    pub(super) id: String,
    /// docs/spec/files/storage.yaml, Local
    pub(super) row: Option<OverlayRow>,
}

/// docs/spec/runtime/dispatch.yaml, Systems
pub(super) struct Position {
    pub(super) time: Option<i64>,
    pub(super) id: Option<String>,
    pub(super) inclusive: bool,
}

impl Position {
    /// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/storage/reads.md, System
    #[expect(
        clippy::cast_possible_truncation,
        reason = "docs/spec/runtime/dispatch.yaml, Systems"
    )]
    pub(super) fn seek(
        range: &Range,
        after: Option<&[ColValue]>,
        order: Order,
        created: bool,
    ) -> Option<Self> {
        let from = |time, id, inclusive| {
            Some(Self {
                time,
                id,
                inclusive,
            })
        };
        match (created, after) {
            (true, Some([ColValue::Real(time), ColValue::Text(id)]))
            | (false, Some([ColValue::Text(id), ColValue::Real(time)])) => {
                return from(Some(*time as i64), Some(id.clone()), false);
            }
            _ => {}
        }
        let ascending = order == Order::Asc;
        let end = if ascending {
            &range.lower
        } else {
            &range.upper
        };
        let first = (range.equal.first().map(|value| (value, true)))
            .or_else(|| end.as_ref().map(|(value, inclusive)| (value, *inclusive)));
        let Some((edge, inclusive)) = first else {
            return from(None, None, false);
        };
        match (created, edge) {
            (true, ColValue::Real(time)) if !time.is_nan() => {
                let time = match (ascending, inclusive) {
                    (true, true) => time.ceil(),
                    (true, false) => time.floor() + 1.0,
                    (false, true) => time.floor(),
                    (false, false) => time.ceil() - 1.0,
                };
                from(Some(time as i64), None, true)
            }
            (false, ColValue::Text(id)) => from(None, Some(id.clone()), inclusive),
            (_, edge) => {
                let row = if created {
                    ColValue::Real(0.0)
                } else {
                    ColValue::Text(String::new())
                };
                if (edge.compare(&row) == Ordering::Greater) == ascending {
                    None
                } else {
                    from(None, None, false)
                }
            }
        }
    }
}

impl Txn<'_> {
    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(super) fn system_records(
        &self,
        system: System,
        page: &Walk<'_>,
        staged: &dyn Staged,
    ) -> Result<Vec<Record>, StorageError> {
        Ok(match system {
            System::Files => self
                .own(&mut |keys, identity| keys.file_page(identity, page))?
                .into_iter()
                .map(|file| Record {
                    // docs/spec/files/storage.yaml, Delete, Local
                    row: (!staged.hidden(&file.storage_id)
                        && (staged.local() || file.state != FileState::Local))
                        .then(|| file.row())
                        .flatten(),
                    time: file.created_time,
                    id: file.storage_id,
                })
                .collect(),
            System::Jobs => self
                .schedule_keys(&mut |keys, identity| keys.schedule_page(identity, page))?
                .into_iter()
                .map(|job| Record {
                    row: Some(job.row(staged.canceled(&job.job_id))),
                    time: Some(job.created_time),
                    id: job.job_id,
                })
                .collect(),
        })
    }
}

impl ScheduledJob {
    /// docs/spec/runtime/dispatch.yaml, Systems
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/dispatch.yaml, Systems"
    )]
    pub fn row(&self, canceled: Option<i64>) -> OverlayRow {
        rendered();
        let (state, updated) = match canceled {
            Some(at) if self.state == ScheduledState::Pending => ("canceled", at),
            _ => (state_name(self.state), self.updated_time),
        };
        let mut told = Object::new();
        if state == "failed" {
            told.insert("error", text(self.error.as_deref().unwrap_or_default()));
        }
        told.insert("kind", text(state));
        let mut fields = Object::new();
        fields.insert("args", Value::Array(vec![self.args.clone()]));
        if matches!(state, "success" | "failed" | "canceled") {
            fields.insert("completedTime", Value::Float64(updated as f64));
        }
        fields.insert("name", Value::String(function_path(&self.name).concat()));
        fields.insert("scheduledTime", Value::Float64(self.due_time as f64));
        fields.insert("state", Value::Object(told));
        OverlayRow {
            id: self.job_id.clone(),
            creation_time: self.created_time as f64,
            fields,
        }
    }
}

impl FileMetadata {
    /// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/files/hosted.yaml, Dated
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/runtime/dispatch.yaml, Systems"
    )]
    pub fn row(&self) -> Option<OverlayRow> {
        let created = self.created_time?;
        rendered();
        let mut fields = Object::new();
        if let Some(content_type) = &self.content_type {
            fields.insert("contentType", text(content_type));
        }
        fields.insert("sha256", Value::String(sha256_base64(&self.sha256)));
        fields.insert("size", Value::Float64(self.size as f64));
        Some(OverlayRow {
            id: self.storage_id.clone(),
            creation_time: created as f64,
            fields,
        })
    }
}

impl OverlayRow {
    /// docs/spec/runtime/dispatch.yaml, Systems
    #[must_use]
    pub fn document(mut self) -> Object {
        self.fields
            .insert("_creationTime", Value::Float64(self.creation_time));
        self.fields.insert("_id", Value::String(self.id));
        self.fields
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
#[must_use]
pub fn function_path(name: &str) -> [&str; 4] {
    let (module, export) = name.split_once(':').unwrap_or((name, "default"));
    let file = module.rsplit('/').next().unwrap_or(module);
    let suffix = if file.rfind('.').is_some_and(|at| at > 0) {
        ""
    } else {
        ".js"
    };
    [module, suffix, ":", export]
}

fn rendered() {
    #[cfg(feature = "counters")]
    crate::RENDERED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

const fn state_name(state: ScheduledState) -> &'static str {
    match state {
        ScheduledState::Pending => "pending",
        ScheduledState::InProgress { .. } => "inProgress",
        ScheduledState::Complete => "success",
        ScheduledState::Failed => "failed",
        ScheduledState::Canceled => "canceled",
    }
}

fn sha256_base64(hex: &str) -> String {
    value::Hex::decode(hex).map_or_else(String::new, |bytes| {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    })
}
