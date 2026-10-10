use std::{future::Future, pin::Pin};

use crate::RemoteResult;

pub type RemoteDownloadFuture<'a> = Pin<Box<dyn Future<Output = RemoteResult<u32>> + Send + 'a>>;

/// The host's read of a file from the URL the deployment answered for it: it appends the body to
/// the store's stage `stage` and answers the HTTP status.
pub trait RemoteDownloader {
    fn download(&mut self, url: String, stage: u64) -> RemoteDownloadFuture<'_>;
}
