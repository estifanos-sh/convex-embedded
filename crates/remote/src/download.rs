use std::{future::Future, pin::Pin};

use crate::RemoteResult;

pub type RemoteDownloadFuture<'a> = Pin<Box<dyn Future<Output = RemoteResult<u32>> + Send + 'a>>;

/// The host's read of a file from the URL the deployment answered for it: it appends the body to
/// the store's stage `stage` in appends of at most `chunk` bytes, the stage's chunk, so no append
/// holds more than one chunk in the store's memory, and answers the HTTP status. The future it
/// answers owns what it needs, since the download lane holds it across the actor's turns.
pub trait RemoteDownloader {
    fn download(&mut self, url: String, stage: u64, chunk: u32) -> RemoteDownloadFuture<'static>;
}
