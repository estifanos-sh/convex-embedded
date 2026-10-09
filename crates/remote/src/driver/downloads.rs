//! Installing the hosted files held pages name, through the host downloader.

use storage::PendingDownload;

use super::{rows::retry_wait, session::Session, DOWNLOAD_DRAIN_LIMIT};
use crate::{codec, download::RemoteDownloader, ChangedRow, RemoteResult, RemoteTick};

/// The download lane: the host's read of each waiting file's bytes, checked against what the
/// deployment answered for it before the store installs them.
pub(super) struct Downloads {
    downloader: Box<dyn RemoteDownloader + Send>,
    /// The download a turn took last, so one whose transfer keeps failing never stands in front
    /// of those after it: the next turn starts past it, and wraps around.
    after: Option<String>,
    /// Turns in a row whose every transfer failed.
    failures: u32,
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
            failures: 0,
            due: None,
        }
    }

    /// When the lane next owes a turn, which the driver asks the host to wake the actor for.
    #[must_use]
    pub(super) fn due(&self) -> Option<u64> {
        self.due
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
            let Ok(bytes) = self.downloader.download(download.file.url.clone()).await else {
                failed = true;
                continue;
            };
            if !Self::matches(&download, &bytes) {
                failed = true;
                continue;
            }
            let local = download.local_storage_id.clone();
            let installed = session
                .store
                .write(move |store| Ok(store.download().install(&download, bytes)?))?;
            if installed {
                installed_any = true;
                tick.changed_rows.push(ChangedRow {
                    table: "_storage".to_owned(),
                    id: local,
                    fields: Vec::new(),
                });
            }
        }
        if installed_any || !failed {
            self.failures = 0;
            self.due = (installed_any && (more || failed)).then_some(now);
        } else {
            let wait = retry_wait(self.failures);
            self.failures = self.failures.saturating_add(1);
            self.due = Some(now.saturating_add(wait));
        }
        Ok(tick)
    }

    /// Whether `bytes` are the file `download` names: its size and its digest.
    fn matches(download: &PendingDownload, bytes: &[u8]) -> bool {
        i64::try_from(bytes.len()).is_ok_and(|size| size == download.file.size)
            && codec::sha256_hex(bytes) == download.file.sha256
    }
}
