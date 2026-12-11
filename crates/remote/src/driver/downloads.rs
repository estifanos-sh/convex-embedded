//! docs/spec/sync/remote.yaml, Downloaded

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
    /// docs/spec/sync/remote.yaml, Downloaded
    Took { get: Get, failed: bool, owed: bool },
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
        if let Walk::Took { owed, .. } = &mut self.walk {
            *owed = true;
        } else {
            self.walk = Walk::Owed;
        }
    }

    /// docs/spec/files/hosted.yaml, Downloads
    pub(super) fn pulled(&mut self) {
        if !self.retry.failing() {
            self.owe();
        }
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if let Walk::Owed = self.walk {
            self.walk = Walk::Rest;
            self.step(session, &mut tick, None, false, false)?;
        }
        Ok(tick)
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    pub(super) fn downloaded(
        &mut self,
        session: &mut Session,
        op: OpId,
        status: &Result<u32, String>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let (get, failed, owed) = match std::mem::take(&mut self.walk) {
            Walk::Took { get, failed, owed } if get.op == op => (get, failed, owed),
            walk => {
                self.walk = walk;
                return Ok(tick);
            }
        };
        let after = get.download.local_storage_id.clone();
        let failed = match Self::install(session, get, matches!(status, Ok(200..=299)))? {
            Some(true) => {
                tick.row(Self::changed(after.clone()));
                failed
            }
            Some(false) => failed,
            None => true,
        };
        self.step(session, &mut tick, Some(after), failed, owed)?;
        Ok(tick)
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    fn step(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        mut after: Option<String>,
        failed: bool,
        owed: bool,
    ) -> RemoteResult<()> {
        loop {
            let from = after.take();
            let next = session
                .store
                .read(move |store| Ok(store.download().page(from.as_deref(), 1)?))?
                .pop();
            let Some(download) = next else {
                self.retry = if failed { Retry::Backoff } else { Retry::Clear };
                self.walk = if owed { Walk::Owed } else { Walk::Rest };
                return Ok(());
            };
            after = Some(download.local_storage_id.clone());
            let held = download.clone();
            if session
                .store
                .write(move |store| Ok(store.download().install(&held, None)?))?
            {
                tick.row(Self::changed(download.local_storage_id));
                continue;
            }
            let opened = session.store.write(|store| Ok(store.stage().open()?))?;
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
                failed,
                owed,
            };
            return Ok(());
        }
    }

    /// docs/spec/sync/remote.yaml, Downloaded
    fn install(session: &mut Session, get: Get, succeeded: bool) -> RemoteResult<Option<bool>> {
        let Get {
            download, stage, ..
        } = get;
        if !succeeded {
            session.store.write(move |store| {
                store.stage().discard(stage);
                Ok(())
            })?;
            return Ok(None);
        }
        session.store.write(move |store| {
            let (sha256, size) = store.stage().digest(stage)?;
            if sha256 != download.file.sha256
                || i64::try_from(size).ok() != Some(download.file.size)
            {
                store.stage().discard(stage);
                return Ok(None);
            }
            Ok(Some(store.download().install(&download, Some(stage))?))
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
