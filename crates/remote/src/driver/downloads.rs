//! Installing the hosted files held pages name, through the host downloader.

use std::{
    collections::VecDeque,
    task::{Context, Poll},
};

use storage::PendingDownload;

use super::{retry::Retry, session::Session, DOWNLOAD_DRAIN_LIMIT};
use crate::{
    download::{RemoteDownloadFuture, RemoteDownloader},
    ChangedRow, RemoteResult, RemoteTick,
};

/// The download lane: the host's read of each waiting file's bytes, checked against what the
/// deployment answered for it before the store installs them.
///
/// The read runs beside the actor, never inside a turn: a round takes up to
/// [`DOWNLOAD_DRAIN_LIMIT`] waiting downloads one transfer at a time, holding the one in flight as
/// a [`Get`] the actor's wait polls beside its socket and commands, so pushes, feeds and pages
/// carry on while the bytes move. Each transfer's answer is an event the actor hands to
/// [`Self::fetched`], which installs the file and starts the round's next.
pub(super) struct Downloads {
    downloader: Box<dyn RemoteDownloader + Send>,
    /// The download a round took last, so one whose transfer keeps failing never stands in front
    /// of those after it: the next round starts past it, and wraps around.
    after: Option<String>,
    /// Paces the rounds after one whose every transfer failed.
    retry: Retry,
    /// When the lane next owes a round: at once while downloads wait behind the ones a round took,
    /// and after a round whose every transfer failed, twice the last wait, as a refused page does.
    due: Option<u64>,
    round: Option<Round>,
}

/// The downloads one round took and has yet to take, and what it has done so far.
struct Round {
    waiting: VecDeque<PendingDownload>,
    /// Whether more downloads waited past those the round took.
    more: bool,
    installed: bool,
    failed: bool,
    get: Option<Get>,
}

/// A file whose bytes the host is appending to `stage`.
struct Get {
    download: PendingDownload,
    stage: u64,
    transfer: RemoteDownloadFuture<'static>,
}

impl Downloads {
    #[must_use]
    pub(super) fn new(downloader: Box<dyn RemoteDownloader + Send>) -> Self {
        Self {
            downloader,
            after: None,
            retry: Retry::default(),
            due: None,
            round: None,
        }
    }

    /// When the lane next owes a round, which the driver asks the host to wake the actor for: none
    /// while one is under way, since its transfer's answer is the event that carries it on.
    #[must_use]
    pub(super) fn due(&self) -> Option<u64> {
        self.due.filter(|_| self.round.is_none())
    }

    /// Whether the lane's round has fallen due by `now`: a wake for it runs the drain.
    #[must_use]
    pub(super) fn owed(&self, now: u64) -> bool {
        self.due().is_some_and(|due| due <= now)
    }

    /// A page left a file waiting: the lane owes a round now, unless it is backing off.
    pub(super) fn owe(&mut self, now: u64) {
        self.due.get_or_insert(now);
    }

    /// Starts a round of up to [`DOWNLOAD_DRAIN_LIMIT`] waiting downloads, unless one is under way
    /// or the lane is backing off. A transfer that fails, or answers bytes other than the file's,
    /// leaves its download waiting for a later round: the lane owes the next at once after a round
    /// that installed one, and after a round that installed none once its backoff falls due.
    pub(super) fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let now = session.clock.monotonic_ms();
        if self.round.is_some() || self.due.is_some_and(|due| now < due) {
            return Ok(tick);
        }
        let after = self.after.clone();
        let mut waiting = session.store.read(move |store| {
            Ok(store
                .download()
                .page(after.as_deref(), DOWNLOAD_DRAIN_LIMIT + 1)?)
        })?;
        if waiting.is_empty() && self.after.is_some() {
            self.after = None;
            waiting = session
                .store
                .read(|store| Ok(store.download().page(None, DOWNLOAD_DRAIN_LIMIT + 1)?))?;
        }
        let more = waiting.len() > DOWNLOAD_DRAIN_LIMIT;
        waiting.truncate(DOWNLOAD_DRAIN_LIMIT);
        self.due = None;
        self.round = Some(Round {
            waiting: waiting.into(),
            more,
            installed: false,
            failed: false,
            get: None,
        });
        self.step(session, &mut tick)?;
        Ok(tick)
    }

    /// The host's answer to the transfer in flight, once it has one; pending while there is none.
    pub(super) fn poll(&mut self, cx: &mut Context<'_>) -> Poll<RemoteResult<u32>> {
        match self.round.as_mut().and_then(|round| round.get.as_mut()) {
            Some(get) => get.transfer.as_mut().poll(cx),
            None => Poll::Pending,
        }
    }

    /// Installs the file the transfer in flight read, answered `status`, then carries the round
    /// on. A failed transfer, or one whose bytes are not the file's, drops its stage and leaves
    /// the download waiting.
    pub(super) fn fetched(
        &mut self,
        session: &mut Session,
        status: &RemoteResult<u32>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let Some(get) = self.round.as_mut().and_then(|round| round.get.take()) else {
            return Ok(tick);
        };
        let local = get.download.local_storage_id.clone();
        let installed = Self::install(session, get, matches!(status, Ok(200..=299)))?;
        if let Some(round) = self.round.as_mut() {
            match installed {
                Some(true) => {
                    round.installed = true;
                    tick.row(Self::changed(local));
                }
                Some(false) => {}
                None => round.failed = true,
            }
        }
        self.step(session, &mut tick)?;
        Ok(tick)
    }

    /// Takes the round's downloads until one needs a transfer, which it starts, or the round
    /// ends. A download whose bytes the store already holds installs by reference.
    fn step(&mut self, session: &mut Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        while let Some(download) = self
            .round
            .as_mut()
            .and_then(|round| round.waiting.pop_front())
        {
            self.after = Some(download.local_storage_id.clone());
            let held = download.clone();
            if session
                .store
                .write(move |store| Ok(store.download().install(&held, None)?))?
            {
                if let Some(round) = self.round.as_mut() {
                    round.installed = true;
                }
                tick.row(Self::changed(download.local_storage_id));
                continue;
            }
            let opened = session.store.write(|store| Ok(store.stage().open()?))?;
            let stage = opened.stage;
            let chunk = u32::try_from(opened.chunk).unwrap_or(u32::MAX);
            let transfer = self
                .downloader
                .download(download.file.url.clone(), stage, chunk);
            if let Some(round) = self.round.as_mut() {
                round.get = Some(Get {
                    download,
                    stage,
                    transfer,
                });
            }
            return Ok(());
        }
        if let Some(round) = self.round.take() {
            let now = session.clock.monotonic_ms();
            let next = if round.installed || !round.failed {
                self.retry.reset();
                (round.installed && (round.more || round.failed)).then_some(now)
            } else {
                Some(now.saturating_add(self.retry.fail()))
            };
            self.due = next.or(self.due);
        }
        Ok(())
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
        }
    }
}
