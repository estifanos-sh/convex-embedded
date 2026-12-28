//! docs/spec/runtime/dispatch.yaml, Systems

use storage::{Account, OverlayRow, Placed, Plan, PlanAnswer, Staged, StorageError, System};
use value::{Object, Tag, Value};

use super::session::{Fault, Session, authored, invalid, system};
use super::state::{Log, LogMark};

/// docs/spec/runtime/dispatch.yaml, Systems
trait SystemTable {
    /// docs/spec/runtime/dispatch.yaml, Tracked
    fn key(&self) -> &str;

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
        System::Files.key()
    }

    fn row(&self, session: &Session<'_, '_>, local: &str) -> Result<Option<Object>, Fault> {
        if session.deleted(local) {
            return Ok(None);
        }
        if let Some((file, _)) = session.stored(local) {
            return Ok(file.row().map(OverlayRow::document));
        }
        let file = session.env.store.files().read(local).map_err(authored)?;
        file.as_ref()
            .map_or(Ok(()), |file| session.readable(file))?;
        Ok(file
            .as_ref()
            .and_then(storage::FileMetadata::row)
            .map(OverlayRow::document))
    }

    fn missed(&self, session: &mut Session<'_, '_>, local: &str, id: &str) -> Result<(), Fault> {
        session.unfiled(local, id)?;
        Ok(())
    }

    fn uninstalled(&self, session: &mut Session<'_, '_>, id: &str) -> Result<(), Fault> {
        session.observe(|tracker| tracker.doc(self.key(), id));
        self.missed(session, id, id)
    }
}

impl SystemTable for Jobs {
    fn key(&self) -> &'static str {
        System::Jobs.key()
    }

    fn row(&self, session: &Session<'_, '_>, local: &str) -> Result<Option<Object>, Fault> {
        Ok(
            match session.log().and_then(|log| log.schedules.get(local)) {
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

    fn row(&self, _: &Session<'_, '_>, _: &str) -> Result<Option<Object>, Fault> {
        Err(unknown_table(&self.0))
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
            self.observe(|tracker| tracker.doc(table.key(), &local));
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
    fn job_row(&self, job: &storage::ScheduledJob) -> Object {
        job.row(self.canceled(&job.job_id)).document()
    }

    fn canceled(&self, job: &str) -> Option<i64> {
        Some(self.log()?.cancels.get(job)?.now_ms)
    }

    /// docs/spec/runtime/dispatch.yaml, Systems; docs/spec/runtime/meta.yaml, Stale
    pub(super) fn planned(
        &mut self,
        plan: &Plan,
        seen: LogMark,
        account: Account,
    ) -> Result<PlanAnswer, StorageError> {
        let documents = self.env.store.documents();
        let Some(system) = System::decode(&plan.table) else {
            return documents.plan(plan, self.state.meter.tally(), account);
        };
        let staged = Stood {
            log: self.log(),
            seen,
            system,
            local: self.state.device(),
        };
        documents.system(system, plan, &staged)
    }
}

/// docs/spec/runtime/dispatch.yaml, Systems
struct Stood<'a> {
    log: Option<&'a Log>,
    seen: LogMark,
    system: System,
    local: bool,
}

impl Staged for Stood<'_> {
    fn placed(&self) -> Option<&Placed> {
        let log = self.log?;
        Some(match self.system {
            System::Files => &log.files.placed,
            System::Jobs => &log.schedules.placed,
        })
    }

    fn row(&self, at: usize) -> Option<OverlayRow> {
        let log = self.log?;
        match self.system {
            System::Files => {
                let (file, _) = log.files.at(at, self.seen.files)?;
                (!self.hidden(&file.storage_id))
                    .then(|| file.row())
                    .flatten()
            }
            System::Jobs => {
                let job = log.schedules.at(at, self.seen.schedules)?;
                Some(job.row(self.canceled(&job.job_id)))
            }
        }
    }

    fn canceled(&self, job: &str) -> Option<i64> {
        Some(self.log?.cancels.before(job, self.seen.cancels)?.now_ms)
    }

    fn hidden(&self, file: &str) -> bool {
        self.log
            .is_some_and(|log| log.deletes.before(file, self.seen.deletes).is_some())
    }

    fn local(&self) -> bool {
        self.local
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown_table(table: &str) -> Fault {
    invalid(&format!("unknown table: {table}"))
}
