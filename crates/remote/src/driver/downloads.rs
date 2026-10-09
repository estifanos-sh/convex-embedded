//! Installing the hosted files held pages name, through the host downloader.

use std::time::Duration;

use storage::PendingDownload;

use super::{session::Session, DOWNLOAD_DRAIN_LIMIT};
use crate::{codec, download::RemoteDownloader, ChangedRow, RemoteResult, RemoteTick};

/// The download lane: the host's read of each waiting file's bytes, checked against what the
/// deployment answered for it before the store installs them.
pub struct Downloads {
    downloader: Box<dyn RemoteDownloader + Send>,
    /// The download a turn took last, so one whose transfer keeps failing never stands in front
    /// of those after it: the next turn starts past it, and wraps around.
    after: Option<String>,
}

impl Downloads {
    #[must_use]
    pub fn new(downloader: Box<dyn RemoteDownloader + Send>) -> Self {
        Self {
            downloader,
            after: None,
        }
    }

    /// Installs up to [`DOWNLOAD_DRAIN_LIMIT`] waiting downloads. A transfer that fails, or answers
    /// bytes other than the file's, leaves its download waiting for a later turn; while some
    /// wait past a turn that installed one, the host is asked to wake the actor for the next.
    pub async fn drain(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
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
        for download in waiting {
            self.after = Some(download.local_storage_id.clone());
            let Ok(bytes) = self.downloader.download(download.file.url.clone()).await else {
                continue;
            };
            if !Self::matches(&download, &bytes) {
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
        // Only a turn that installed something asks for the next: one whose every transfer failed
        // waits for an event, rather than retrying on a loop.
        if more && installed_any {
            session.transport.arm_wake(Duration::ZERO);
        }
        Ok(tick)
    }

    /// Whether `bytes` are the file `download` names: its size and its digest.
    fn matches(download: &PendingDownload, bytes: &[u8]) -> bool {
        i64::try_from(bytes.len()).is_ok_and(|size| size == download.file.size)
            && codec::sha256_hex(bytes) == download.file.sha256
    }
}
