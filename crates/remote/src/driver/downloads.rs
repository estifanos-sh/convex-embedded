//! Installing the hosted files held pages name, through the host's read of each.

use storage::PendingDownload;

use super::{
    Effect,
    ops::{Host, OpId, Retry},
    session::Session,
};
use crate::{ChangedRow, RemoteResult, RemoteTick};

/// The download lane: the host's read of each waiting file's bytes, checked against what the
/// deployment answered for it before the store installs them.
///
/// The read runs beside the driver, never inside a turn: a walk takes the waiting downloads from
/// the front of the queue to its end, once, one transfer at a time (`Effect::Download`), each
/// claim past the one before, so a file whose transfer keeps failing never stands in front of
/// those after it, however many fail. Each transfer's answer (`Input::Downloaded`) installs the
/// file and carries the walk on. A walk that failed a transfer leaves its file waiting, and the
/// next walk waits for the host's reconnect clock; one a page owed meanwhile starts at once, and a
/// pull owes none.
/// A transfer that answers anything but the file's bytes, a 404 and a whole body that is not the
/// file's included, ends nothing: the file stays pending, read again with the rest
/// (docs/spec/files/hosted.yaml, Missing, Refused).
#[derive(Default)]
pub(super) struct Downloads {
    walk: Walk,
    /// The last walk failed a transfer: the clock owes the next, and the lane fails until a walk
    /// ends without failure.
    retry: Retry,
}

/// Where the lane's walk of the download queue stands.
#[derive(Default)]
enum Walk {
    /// No walk is under way or owed.
    #[default]
    Rest,
    /// A page left a file waiting, a pull asked, or the clock fired: a walk is owed.
    Owed,
    /// A walk under way, waiting on the transfer of the download it took last, which the next
    /// step reads past: whether an earlier transfer of the walk failed, and whether another walk
    /// is owed once it ends.
    Took { get: Get, failed: bool, owed: bool },
}

/// A file whose bytes the host is appending to `stage`, read by the transfer `op`.
struct Get {
    op: OpId,
    download: PendingDownload,
    stage: u64,
    transfer: Transfer,
}

/// Whether the host was asked to drop the transfer, which answers either way.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Asked,
    Canceled,
}

impl Downloads {
    /// Whether the lane waits for the host's reconnect clock.
    pub(super) fn retrying(&self) -> bool {
        self.retry.waiting()
    }

    /// Whether a walk failed and no walk has ended without failure since.
    pub(super) fn failing(&self) -> bool {
        self.retry.failing()
    }

    /// The reconnect clock fired, or the network came up: the files a walk failed are read again.
    pub(super) fn retry(&mut self) {
        if self.retry.waiting() {
            self.retry.fired();
            self.owe();
        }
    }

    /// Asks the host to drop the transfer in flight, once. Its answer still ends the walk's step.
    pub(super) fn abandon(&mut self, session: &mut Session) {
        if let Walk::Took { get, .. } = &mut self.walk
            && get.transfer == Transfer::Asked
        {
            get.transfer = Transfer::Canceled;
            session.effects.push(Effect::Cancel { op: get.op });
        }
    }

    /// A page left a file waiting: the lane owes a walk.
    pub(super) fn owe(&mut self) {
        if let Walk::Took { owed, .. } = &mut self.walk {
            *owed = true;
        } else {
            self.walk = Walk::Owed;
        }
    }

    /// A pull asks: the lane owes a walk, unless one failed a transfer, whose files wait for the
    /// next connection event (docs/spec/files/hosted.yaml, Downloads).
    pub(super) fn pulled(&mut self) {
        if !self.retry.failing() {
            self.owe();
        }
    }

    /// Starts the walk the lane owes, unless one is under way.
    pub(super) fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if let Walk::Owed = self.walk {
            self.walk = Walk::Rest;
            self.step(session, &mut tick, None, false, false)?;
        }
        Ok(tick)
    }

    /// Installs the file the transfer `op` read, answered `status`, then carries the walk on. A
    /// failed transfer, or one whose bytes are not the file's, drops its stage and leaves the
    /// download waiting.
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

    /// Takes the walk's downloads past `after` until one needs a transfer, which it starts, or the
    /// walk ends. A download whose bytes the store already holds installs by reference.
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

    /// Installs the bytes a transfer appended to its stage, once it `succeeded`. Answers whether
    /// it installed, or `None` when the transfer failed or its bytes are not the file's; the stage
    /// is dropped unless the install published it.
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
