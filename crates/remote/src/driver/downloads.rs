//! Installing the hosted files held pages name, through the host downloader.

use storage::PendingDownload;

use super::{retry::Retry, session::Session, DOWNLOAD_DRAIN_LIMIT};
use crate::{download::RemoteDownloader, ChangedRow, RemoteResult, RemoteTick};

/// The download lane: the host's read of each waiting file's bytes, checked against what the
/// deployment answered for it before the store installs them.
pub(super) struct Downloads {
    downloader: Box<dyn RemoteDownloader + Send>,
    /// The download a turn took last, so one whose transfer keeps failing never stands in front
    /// of those after it: the next turn starts past it, and wraps around.
    after: Option<String>,
    /// Paces the turns after one whose every transfer failed.
    retry: Retry,
    /// When the lane next owes a turn: at once while downloads wait behind the ones a turn took,
    /// and after a turn whose every transfer failed, twice the last wait, as a refused page does.
    due: Option<u64>,
}

impl Downloads {
    #[must_use]
    pub(super) fn new(downloader: Box<dyn RemoteDownloader + Send>) -> Self {
        Self {
            downloader,
            after: None,
            retry: Retry::default(),
            due: None,
        }
    }

    /// When the lane next owes a turn, which the driver asks the host to wake the actor for.
    #[must_use]
    pub(super) fn due(&self) -> Option<u64> {
        self.due
    }

    /// Whether the lane's turn has fallen due by `now`: a wake for it runs the drain.
    #[must_use]
    pub(super) fn owed(&self, now: u64) -> bool {
        self.due.is_some_and(|due| due <= now)
    }

    /// A page left a file waiting: the lane owes a turn now, unless it is backing off.
    pub(super) fn owe(&mut self, now: u64) {
        self.due.get_or_insert(now);
    }

    /// Installs up to [`DOWNLOAD_DRAIN_LIMIT`] waiting downloads. A transfer that fails, or answers
    /// bytes other than the file's, leaves its download waiting for a later turn: the lane owes
    /// the next at once after a turn that installed one, and after a turn that installed none
    /// once its backoff falls due.
    pub(super) async fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let now = session.clock.monotonic_ms();
        if self.due.is_some_and(|due| now < due) {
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
        let mut installed_any = false;
        let mut failed = false;
        for download in waiting {
            self.after = Some(download.local_storage_id.clone());
            let local = download.local_storage_id.clone();
            let Some(installed) = self.transfer(session, download).await? else {
                failed = true;
                continue;
            };
            if installed {
                installed_any = true;
                tick.row(ChangedRow {
                    table: "_storage".to_owned(),
                    id: local,
                    fields: Vec::new(),
                });
            }
        }
        if installed_any || !failed {
            self.retry.reset();
            self.due = (installed_any && (more || failed)).then_some(now);
        } else {
            self.due = Some(now.saturating_add(self.retry.fail()));
        }
        Ok(tick)
    }

    /// Installs one download: by reference when the store already holds its bytes, else from a
    /// stage the host appends the response to. Answers whether it installed, or `None` when the
    /// transfer failed or its bytes are not the file's; the stage is dropped unless the install
    /// published it.
    async fn transfer(
        &mut self,
        session: &mut Session,
        download: PendingDownload,
    ) -> RemoteResult<Option<bool>> {
        let held = download.clone();
        if session
            .store
            .write(move |store| Ok(store.download().install(&held, None)?))?
        {
            return Ok(Some(true));
        }
        let opened = session.store.write(|store| Ok(store.stage().open()?))?;
        let stage = opened.stage;
        let chunk = u32::try_from(opened.chunk).unwrap_or(u32::MAX);
        let status = self
            .downloader
            .download(download.file.url.clone(), stage, chunk)
            .await;
        if !matches!(status, Ok(200..=299)) {
            session
                .store
                .write(move |store| Ok(store.stage().discard(stage)?))?;
            return Ok(None);
        }
        let installed = session.store.write(move |store| {
            let (sha256, size) = store.stage().digest(stage)?;
            if sha256 != download.file.sha256
                || i64::try_from(size).ok() != Some(download.file.size)
            {
                store.stage().discard(stage)?;
                return Ok(None);
            }
            Ok(Some(store.download().install(&download, Some(stage))?))
        })?;
        Ok(installed)
    }
}
