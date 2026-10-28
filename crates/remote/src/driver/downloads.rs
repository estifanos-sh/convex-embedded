//! Installing the hosted files held pages name, through the host's read of each.

use storage::PendingDownload;

use super::{
    ops::{Host, OpId, Retry},
    session::Session,
    Effect,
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
/// next walk waits for the host's reconnect clock; one a page owed meanwhile starts at once. An
/// answer reading again would repeat ends its download instead (docs/spec/files/hosted.yaml,
/// Missing, Refused): a 404 as the deployment's deleted file, bytes that are not the file's as a
/// refused download no walk reads again.
#[derive(Default)]
pub(super) struct Downloads {
    walk: Option<Walk>,
    /// A page left a file waiting, a pull asked, or the clock fired: a walk is owed.
    owed: bool,
    /// The last walk failed a transfer: the clock owes the next, and the lane fails until a walk
    /// ends without failure.
    retry: Retry,
}

/// One walk of the download queue: the download it took last, whether a transfer failed, and the
/// transfer in flight.
#[derive(Default)]
struct Walk {
    after: Option<String>,
    failed: bool,
    get: Option<Get>,
}

/// What a transfer's status says of the file it read.
enum Fetched {
    /// The URL answered its bytes.
    Body,
    /// The URL answered that the deployment holds no such file.
    Missing,
    /// The transfer failed, which reading again may cure.
    Failed,
}

/// A file whose bytes the host is appending to `stage`.
struct Get {
    op: OpId,
    download: PendingDownload,
    stage: u64,
    canceled: bool,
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
            self.owed = true;
        }
    }

    /// Asks the host to drop the transfer in flight, once. Its answer still ends the walk's step.
    pub(super) fn abandon(&mut self, session: &mut Session) {
        if let Some(get) = self.walk.as_mut().and_then(|walk| walk.get.as_mut()) {
            if !get.canceled {
                get.canceled = true;
                session.effects.push(Effect::Cancel { op: get.op });
            }
        }
    }

    /// A page left a file waiting, or a pull asks: the lane owes a walk.
    pub(super) fn owe(&mut self) {
        self.owed = true;
    }

    /// Starts the walk the lane owes, unless one is under way.
    pub(super) fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.walk.is_some() || !self.owed {
            return Ok(tick);
        }
        self.owed = false;
        self.walk = Some(Walk::default());
        self.step(session, &mut tick)?;
        Ok(tick)
    }

    /// Installs the file the transfer `op` read, answered `status`, then carries the walk on. A
    /// failed transfer drops its stage and leaves the download waiting; a missing file ends its
    /// download as deleted, and bytes that are not the file's refuse it.
    pub(super) fn downloaded(
        &mut self,
        session: &mut Session,
        op: OpId,
        status: &Result<u32, String>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let Some(walk) = self.walk.as_mut() else {
            return Ok(tick);
        };
        let Some(get) = walk.get.take_if(|get| get.op == op) else {
            return Ok(tick);
        };
        let local = get.download.local_storage_id.clone();
        let fetched = match status {
            Ok(200..=299) => Fetched::Body,
            Ok(404) => Fetched::Missing,
            _ => Fetched::Failed,
        };
        match Self::install(session, get, fetched)? {
            Some(true) => tick.row(Self::changed(local)),
            Some(false) => {}
            None => walk.failed = true,
        }
        self.step(session, &mut tick)?;
        Ok(tick)
    }

    /// Takes the walk's downloads until one needs a transfer, which it starts, or the walk ends. A
    /// download whose bytes the store already holds installs by reference.
    fn step(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        loop {
            let Some(after) = self.walk.as_ref().map(|walk| walk.after.clone()) else {
                return Ok(());
            };
            let next = session
                .store
                .read(move |store| Ok(store.download().page(after.as_deref(), 1)?))?
                .pop();
            let Some(download) = next else {
                let failed = self.walk.take().is_some_and(|walk| walk.failed);
                self.retry = if failed { Retry::Waiting } else { Retry::Clear };
                return Ok(());
            };
            if let Some(walk) = self.walk.as_mut() {
                walk.after = Some(download.local_storage_id.clone());
            }
            if download.refused {
                continue;
            }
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
            if let Some(walk) = self.walk.as_mut() {
                walk.get = Some(Get {
                    op,
                    download,
                    stage,
                    canceled: false,
                });
            }
            return Ok(());
        }
    }

    /// Settles the download a transfer read as `fetched`: its bytes installed, the file ended as
    /// deleted, or the download refused when its bytes are not the file's. Answers whether its
    /// file changed, or `None` when the transfer failed; the stage is dropped unless the install
    /// published it.
    fn install(session: &mut Session, get: Get, fetched: Fetched) -> RemoteResult<Option<bool>> {
        let Get {
            download, stage, ..
        } = get;
        session.store.write(move |store| {
            if !matches!(fetched, Fetched::Body) {
                store.stage().discard(stage);
                return Ok(match fetched {
                    Fetched::Missing => Some(store.download().gone(&download)?),
                    Fetched::Body | Fetched::Failed => None,
                });
            }
            let (sha256, size) = store.stage().digest(stage)?;
            if sha256 != download.file.sha256
                || i64::try_from(size).ok() != Some(download.file.size)
            {
                store.stage().discard(stage);
                return Ok(Some(store.download().refuse(&download)?));
            }
            Ok(Some(store.download().install(&download, Some(stage))?))
        })
    }

    fn changed(local_storage_id: String) -> ChangedRow {
        ChangedRow {
            table: "_storage".to_owned(),
            id: local_storage_id,
            fields: Vec::new(),
        }
    }
}
