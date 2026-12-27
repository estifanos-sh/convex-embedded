//! docs/spec/runtime/dispatch.yaml, Systems

use std::cmp::Ordering;
use std::collections::VecDeque;

use storage::{ColValue, FileMetadata, Order, ScheduledJob, ScheduledState};
use value::{Object, Tag, Value};

use super::convert::at;
use super::query::{Head, Index, Selection, Source, order_fields};
use super::session::{Fault, Session, authored, invalid, system};
use super::state::{Effects, State};
use super::tracker::Tracker;

/// docs/spec/runtime/dispatch.yaml, Run
fn staged_effects(state: &State) -> Option<&Effects> {
    state.mutation().map(|mutation| &mutation.staged.effects)
}

/// docs/spec/runtime/dispatch.yaml, Systems
type Page<'s> = Box<dyn Iterator<Item = (Option<(i64, String)>, Option<Object>)> + 's>;

/// docs/spec/runtime/dispatch.yaml, Systems
trait SystemTable {
    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn key(&self) -> &str;

    fn staged(&self, _: &Session<'_, '_>) -> Vec<Object> {
        Vec::new()
    }

    fn page<'s>(
        &self,
        session: &'s Session<'_, '_>,
        walk: &storage::Walk<'_>,
    ) -> Result<Page<'s>, Fault>;

    fn row(&self, session: &Session<'_, '_>, local: &str) -> Result<Option<Object>, Fault>;

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    fn found(&self, _: &mut Session<'_, '_>, _: &str) -> Result<(), Fault> {
        Ok(())
    }

    /// docs/spec/files/reads.yaml, Uninstalled
    fn missed(&self, _: &mut Session<'_, '_>, _: &str, _: &str) -> Result<(), Fault> {
        Ok(())
    }

    /// docs/spec/files/reads.yaml, Uninstalled
    fn uninstalled(&self, _: &mut Session<'_, '_>, _: &str) -> Result<(), Fault> {
        Ok(())
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
struct Files;

/// docs/spec/runtime/dispatch.yaml, Systems
struct Jobs;

/// docs/spec/runtime/dispatch.yaml, Systems
struct Unknown(String);

fn system_table(name: &str) -> Box<dyn SystemTable> {
    match name {
        "_storage" => Box::new(Files),
        "_scheduled_functions" => Box::new(Jobs),
        other => Box::new(Unknown(other.to_owned())),
    }
}

impl SystemTable for Files {
    fn key(&self) -> &'static str {
        "_storage"
    }

    fn staged(&self, session: &Session<'_, '_>) -> Vec<Object> {
        (staged_effects(session.state).into_iter())
            .flat_map(|effects| effects.files.iter())
            .filter(|(file, _)| !session.deleted(&file.storage_id))
            .filter_map(|(file, _)| file_row(file))
            .collect()
    }

    fn page<'s>(
        &self,
        session: &'s Session<'_, '_>,
        walk: &storage::Walk<'_>,
    ) -> Result<Page<'s>, Fault> {
        let page = session.env.store.files().page(walk).map_err(authored)?;
        Ok(Box::new(page.into_iter().map(move |file| {
            let stamp = file
                .created_time
                .map(|time| (time, file.storage_id.clone()));
            let row = (!session.deleted(&file.storage_id))
                .then(|| file_row(&file))
                .flatten();
            (stamp, row)
        })))
    }

    fn row(&self, session: &Session<'_, '_>, local: &str) -> Result<Option<Object>, Fault> {
        if session.deleted(local) {
            return Ok(None);
        }
        let effects = staged_effects(session.state);
        Ok(match effects.and_then(|effects| effects.files.get(local)) {
            Some((file, _)) => file_row(file),
            None => (session.env.store.files().read(local).map_err(authored)?)
                .as_ref()
                .and_then(file_row),
        })
    }

    fn missed(&self, session: &mut Session<'_, '_>, local: &str, id: &str) -> Result<(), Fault> {
        session.unfiled(local, id)?;
        Ok(())
    }

    fn uninstalled(&self, session: &mut Session<'_, '_>, id: &str) -> Result<(), Fault> {
        if !session.writing() {
            session.state.reads.tracker.doc(self.key(), id);
        }
        self.missed(session, id, id)
    }
}

impl SystemTable for Jobs {
    fn key(&self) -> &'static str {
        "_scheduled_jobs"
    }

    fn staged(&self, session: &Session<'_, '_>) -> Vec<Object> {
        (staged_effects(session.state).into_iter())
            .flat_map(|effects| effects.schedules.iter())
            .map(|job| session.job_row(job))
            .collect()
    }

    fn page<'s>(
        &self,
        session: &'s Session<'_, '_>,
        walk: &storage::Walk<'_>,
    ) -> Result<Page<'s>, Fault> {
        let page = session.env.store.schedules().page(walk).map_err(authored)?;
        Ok(Box::new(page.into_iter().map(move |job| {
            let row = session.job_row(&job);
            (Some((job.created_time, job.job_id)), Some(row))
        })))
    }

    fn row(&self, session: &Session<'_, '_>, local: &str) -> Result<Option<Object>, Fault> {
        let effects = staged_effects(session.state);
        Ok(
            match effects.and_then(|effects| effects.schedules.get(local)) {
                Some(job) => Some(session.job_row(job)),
                None => (session
                    .env
                    .store
                    .schedules()
                    .read(local)
                    .map_err(authored)?)
                .map(|job| session.job_row(&job)),
            },
        )
    }

    fn found(&self, session: &mut Session<'_, '_>, local: &str) -> Result<(), Fault> {
        session.state.meter.arguments(local).map_err(authored)
    }
}

impl SystemTable for Unknown {
    fn key(&self) -> &str {
        &self.0
    }

    fn page<'s>(&self, _: &'s Session<'_, '_>, _: &storage::Walk<'_>) -> Result<Page<'s>, Fault> {
        Err(unknown_table(&self.0))
    }

    fn row(&self, _: &Session<'_, '_>, _: &str) -> Result<Option<Object>, Fault> {
        Err(unknown_table(&self.0))
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
pub(super) struct SystemRead {
    index: Option<Index>,
    table: Box<dyn SystemTable>,
    at: SystemAt,
    staged: VecDeque<Object>,
    ahead: VecDeque<Object>,
}

/// docs/spec/runtime/dispatch.yaml, Systems
enum SystemAt {
    Unstarted,
    Stored {
        time: Option<i64>,
        id: Option<String>,
        inclusive: bool,
    },
    Walked,
}

impl SystemRead {
    pub(super) fn new(table: &str, index: Option<Index>) -> Self {
        Self {
            index,
            table: system_table(table),
            at: SystemAt::Unstarted,
            staged: VecDeque::new(),
            ahead: VecDeque::new(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn walk(
        &mut self,
        session: &Session<'_, '_>,
        selection: &Selection<'_>,
        take: usize,
    ) -> Result<(), Fault> {
        while self.ahead.is_empty()
            && let SystemAt::Stored {
                time,
                id,
                inclusive,
            } = &mut self.at
        {
            let walk = storage::Walk {
                created: selection.created(),
                order: selection.order,
                limit: take,
                time: *time,
                id: id.as_deref(),
                inclusive: *inclusive,
            };
            let mut last = None;
            let mut count = 0;
            let beyond = self.table.page(session, &walk)?.any(|(stamp, row)| {
                count += 1;
                last = stamp;
                selection.taken(row, &mut self.ahead)
            });
            if let Some((created, row)) = last {
                *time = Some(created);
                *id = Some(row);
                *inclusive = false;
            }
            if beyond || count < take {
                self.at = SystemAt::Walked;
            }
        }
        Ok(())
    }
}

impl Source for SystemRead {
    fn index(&self) -> Option<&Index> {
        self.index.as_ref()
    }

    fn track(&self, _: &Head, tracker: &mut Tracker) {
        tracker.table(self.table.key());
    }

    fn paged(&self, head: &Head, tracker: &mut Tracker) {
        self.track(head, tracker);
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn fetch(&mut self, session: &mut Session<'_, '_>, head: &mut Head) -> Result<(), Fault> {
        let limit = head.limit.unwrap_or(usize::MAX);
        let take = head.hint.min(limit - head.emitted).max(1);
        let index = self.index.take();
        let done = self.merge(session, head, index.as_ref(), take);
        self.index = index;
        head.exhausted |= done? || head.emitted >= limit;
        Ok(())
    }
}

impl SystemRead {
    /// docs/spec/runtime/dispatch.yaml, Systems
    fn merge(
        &mut self,
        session: &Session<'_, '_>,
        head: &mut Head,
        index: Option<&Index>,
        take: usize,
    ) -> Result<bool, Fault> {
        let Head {
            def,
            order,
            filters,
            buffer,
            emitted,
            ..
        } = head;
        let selection = Selection {
            table: &def.name,
            order: *order,
            filters,
            index,
        };
        let fields = order_fields(selection.fields());
        if matches!(self.at, SystemAt::Unstarted) {
            self.staged = self.table.staged(session).into();
            self.staged.retain(|row| selection.admits(row));
            (self.staged.make_contiguous())
                .sort_by(|a, b| compare_keys(a, b, &fields, selection.order));
            self.at = selection.seek();
        }
        for _ in 0..take {
            if self.ahead.is_empty() {
                self.walk(session, &selection, take)?;
            }
            let ahead_first = match (self.ahead.front(), self.staged.front()) {
                (None, None) => break,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (Some(a), Some(b)) => {
                    compare_keys(a, b, &fields, selection.order) != Ordering::Greater
                }
            };
            let row = if ahead_first {
                self.ahead.pop_front()
            } else {
                self.staged.pop_front()
            };
            let Some(row) = row else { break };
            buffer.row(&Value::Object(row).encode());
            *emitted += 1;
        }
        Ok(self.ahead.is_empty() && self.staged.is_empty() && matches!(self.at, SystemAt::Walked))
    }
}

impl Selection<'_> {
    /// docs/spec/runtime/dispatch.yaml, Systems
    fn beyond(&self, document: &Object) -> bool {
        let (_, Some((edge, inclusive))) = self.ends() else {
            return false;
        };
        let Some(field) = self.fields().first() else {
            return false;
        };
        match (ColValue::of(at(document, field)).compare(edge), self.order) {
            (Ordering::Greater, Order::Asc) | (Ordering::Less, Order::Desc) => true,
            (Ordering::Equal, _) => !inclusive,
            _ => false,
        }
    }

    fn taken(&self, row: Option<Object>, ahead: &mut VecDeque<Object>) -> bool {
        let Some(row) = row else {
            return false;
        };
        if self.beyond(&row) {
            return true;
        }
        if self.admits(&row) {
            ahead.push_back(row);
        }
        false
    }

    fn created(&self) -> bool {
        self.fields().first().map(String::as_str) != Some("_id")
    }

    /// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/storage/reads.md, System
    fn seek(&self) -> SystemAt {
        let from = |time, id, inclusive| SystemAt::Stored {
            time,
            id,
            inclusive,
        };
        let Some((edge, inclusive)) = self.ends().0 else {
            return from(None, None, false);
        };
        let created = self.created();
        let ascending = self.order == Order::Asc;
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
                    SystemAt::Walked
                } else {
                    from(None, None, false)
                }
            }
        }
    }
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Systems, Located
    pub(super) fn system_get(&mut self, table: Option<&str>, id: &str) -> Result<Vec<u8>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("system get");
        let named_id = value::RowId::decode(id);
        let named = table.or_else(|| named_id.and_then(value::RowId::table));
        if named.is_some_and(|table| !system(table)) {
            return Err(invalid("User tables cannot be accessed with db.system."));
        }
        let (both, one);
        let candidates: &[&str] = if let Some(held) = named {
            one = [held];
            &one
        } else {
            both = ["_storage", "_scheduled_functions"];
            &both
        };
        for &candidate in candidates {
            let table = system_table(candidate);
            let local = match named_id {
                Some(minted @ value::RowId::Minted { table: owner, .. }) => self
                    .env
                    .store
                    .ids()
                    .resolve(owner, minted)
                    .map_err(authored)?
                    .into_id(),
                Some(hosted) => {
                    if let Some(local) = self.mapped(candidate, hosted)? {
                        local
                    } else {
                        table.uninstalled(self, id)?;
                        continue;
                    }
                }
                None => continue,
            };
            if !self.writing() {
                self.state.reads.tracker.doc(table.key(), &local);
            }
            self.state
                .meter
                .point(candidate, &local)
                .map_err(authored)?;
            if let Some(row) = table.row(self, &local)? {
                table.found(self, &local)?;
                return Ok(Value::Object(row).encode());
            }
            table.missed(self, &local, id)?;
        }
        Ok(vec![Tag::NULL])
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    fn job_row(&self, job: &ScheduledJob) -> Object {
        let canceled =
            staged_effects(self.state).and_then(|effects| effects.cancels.get(&job.job_id));
        let (state, updated) = match canceled {
            Some(cancel) if job.state == ScheduledState::Pending => ("canceled", cancel.now_ms),
            _ => (state_name(job.state), job.updated_time),
        };
        let mut told = Object::new();
        if state == "failed" {
            told.insert("error", text(job.error.as_deref().unwrap_or_default()));
        }
        told.insert("kind", text(state));
        let mut row = Object::new();
        row.insert("_creationTime", Value::Float64(job.created_time as f64));
        row.insert("_id", text(&job.job_id));
        row.insert("args", Value::Array(vec![job.args.clone()]));
        if matches!(state, "success" | "failed" | "canceled") {
            row.insert("completedTime", Value::Float64(updated as f64));
        }
        row.insert(
            "name",
            Value::String(super::registry::path(&job.name).concat()),
        );
        row.insert("scheduledTime", Value::Float64(job.due_time as f64));
        row.insert("state", Value::Object(told));
        row
    }
}

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

/// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/files/hosted.yaml, Dated
fn file_row(file: &FileMetadata) -> Option<Object> {
    let created = file.created_time?;
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(created as f64));
    row.insert("_id", text(&file.storage_id));
    if let Some(content_type) = &file.content_type {
        row.insert("contentType", text(content_type));
    }
    row.insert("sha256", Value::String(sha256_base64(&file.sha256)));
    row.insert("size", Value::Float64(file.size as f64));
    Some(row)
}

/// docs/spec/runtime/dispatch.yaml, Cursored
fn compare_keys(a: &Object, b: &Object, fields: &[String], order: Order) -> Ordering {
    let ordered = fields
        .iter()
        .map(|field| ColValue::of(at(a, field)).compare(&ColValue::of(at(b, field))))
        .find(|ordered| ordered.is_ne())
        .unwrap_or(Ordering::Equal);
    match order {
        Order::Asc => ordered,
        Order::Desc => ordered.reverse(),
    }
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
    use base64::Engine as _;
    value::Hex::decode(hex).map_or_else(String::new, |bytes| {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown_table(table: &str) -> Fault {
    invalid(&format!("unknown table: {table}"))
}
