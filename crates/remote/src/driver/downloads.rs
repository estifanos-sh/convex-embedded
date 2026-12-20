//! docs/spec/sync/remote.yaml, Downloaded

use crate::store::Access::Partition;
use storage::PendingDownload;

use super::{
    Effect,
    ops::{Host, OpId, Retry},
    session::Session,
};
use crate::{ChangedRow, RemoteResult, RemoteTick};

/// docs/spec/files/hosted.yaml, Absent, Refused
#[derive(Default)]
pub(super) struct Downloads {
    walk: Walk,
    /// docs/spec/sync/remote.yaml, Downloaded
    retry: Retry,
}

/// docs/spec/sync/remote.yaml, Downloaded
#[derive(Default)]
enum Walk {
    /// docs/spec/sync/remote.yaml, Downloaded
    #[default]
    Rest,
    /// docs/spec/sync/remote.yaml, Downloaded
    Owed,
    Scan {
        after: Option<String>,
        pass: Pass,
    },
    /// docs/spec/sync/remote.yaml, Downloaded
    Took {
        get: Get,
        pass: Pass,
    },
}

/// docs/spec/sync/remote.yaml, Downloaded, Retried
#[derive(Clone, Copy)]
enum Pass {
    Clear,
    Owed,
    Failed,
}

/// docs/spec/sync/remote.yaml, Downloaded
struct Get {
    op: OpId,
    download: PendingDownload,
    stage: u64,
    transfer: Transfer,
}

/// docs/spec/sync/remote.yaml, Downloaded
#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Asked,
    Canceled,
}

impl Downloads {
    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn retrying(&self) -> bool {
        self.retry.waiting()
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn failing(&self) -> bool {
        self.retry.failing()
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn retry(&mut self) {
        if self.retry.waiting() {
            self.retry.fired();
            self.owe();
        }
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn abandon(&mut self, session: &mut Session) {
        if let Walk::Took { get, .. } = &mut self.walk
            && get.transfer == Transfer::Asked
        {
            get.transfer = Transfer::Canceled;
            session.effects.push(Effect::Cancel { op: get.op });
        }
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn owe(&mut self) {
        match &mut self.walk {
            Walk::Took { pass, .. } | Walk::Scan { pass, .. } => {
                if let Pass::Clear = pass {
                    *pass = Pass::Owed;
                }
            }
            Walk::Rest | Walk::Owed => self.walk = Walk::Owed,
        }
    }

    /// docs/spec/sync/remote.yaml, Downloaded, Tabled
    pub(super) fn end(&mut self, session: &mut Session) -> RemoteResult<()> {
        self.abandon(session);
        let Walk::Took { get, .. } = std::mem::take(&mut self.walk) else {
            return Ok(());
        };
        session.ops.abandon(get.op);
        let stage = get.stage;
        session.store.step(Partition, move |store| {
            store.stage().discard(stage);
            Ok(())
        })
    }

    /// docs/spec/files/hosted.yaml, Downloads
    pub(super) fn pulled(&mut self) {
        if !self.retry.failing() {
            self.owe();
        }
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn drain(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        if let Walk::Owed = self.walk {
            self.walk = Walk::Scan {
                after: None,
                pass: Pass::Clear,
            };
        }
        self.step(session, tick)
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn downloaded(
        &mut self,
        session: &mut Session,
        op: OpId,
        status: &Result<u32, String>,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let Walk::Took { get, pass } = &self.walk else {
            return self.step(session, tick);
        };
        if get.op != op {
            return Ok(());
        }
        let after = get.download.local_storage_id.clone();
        let pass = match Self::install(session, get, matches!(status, Ok(200..=299)))? {
            Some(true) => {
                tick.row(Self::changed(after.clone()));
                *pass
            }
            Some(false) => *pass,
            None => Pass::Failed,
        };
        self.walk = Walk::Scan {
            after: Some(after),
            pass,
        };
        self.step(session, tick)
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    fn step(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        while let Walk::Scan { after, pass } = &mut self.walk {
            let pass = *pass;
            let next = session
                .store
                .step(Partition, |store| {
                    Ok(store.download().page(after.as_deref(), 1)?)
                })?
                .pop();
            let Some(download) = next else {
                (self.retry, self.walk) = match pass {
                    Pass::Clear => (Retry::Clear, Walk::Rest),
                    Pass::Owed => (Retry::Clear, Walk::Owed),
                    Pass::Failed => (Retry::Backoff, Walk::Rest),
                };
                return Ok(());
            };
            if session.store.step(Partition, |store| {
                Ok(store.download().install(&download, None)?)
            })? {
                *after = Some(download.local_storage_id.clone());
                tick.row(Self::changed(download.local_storage_id));
                continue;
            }
            let opened = session
                .store
                .step(Partition, |store| Ok(store.stage().open()?))?;
            let stage = opened.stage;
            let op = session.ops.issue(Host::Fetch { stage })?;
            session.effects.push(Effect::Download {
                op,
                url: download.file.url.clone(),
                chunk: u32::try_from(opened.chunk).unwrap_or(u32::MAX),
            });
            self.walk = Walk::Took {
                get: Get {
                    op,
                    download,
                    stage,
                    transfer: Transfer::Asked,
                },
                pass,
            };
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    /// docs/spec/files/hosted.yaml, Install
    fn install(session: &mut Session, get: &Get, succeeded: bool) -> RemoteResult<Option<bool>> {
        let stage = get.stage;
        let download = &get.download;
        if !succeeded {
            session.store.step(Partition, move |store| {
                store.stage().discard(stage);
                Ok(())
            })?;
            return Ok(None);
        }
        session.store.step(Partition, move |store| {
            let (sha256, size) = store.stage().digest(stage)?;
            if sha256 != download.file.sha256
                || i64::try_from(size).ok() != Some(download.file.size)
            {
                store.stage().discard(stage);
                return Ok(None);
            }
            Ok(Some(store.download().install(download, Some(stage))?))
        })
    }

    fn changed(local_storage_id: String) -> ChangedRow {
        ChangedRow {
            table: "_storage".to_owned(),
            id: local_storage_id,
            fields: Vec::new(),
            paged: false,
            deleted: false,
        }
    }
}
