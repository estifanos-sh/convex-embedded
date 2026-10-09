use std::{future::Future, pin::Pin};

use crate::RemoteResult;

pub type RemoteDownloadFuture<'a> =
    Pin<Box<dyn Future<Output = RemoteResult<Vec<u8>>> + Send + 'a>>;

/// The host's read of a file's bytes from the URL the deployment answered for it.
pub trait RemoteDownloader {
    fn download(&mut self, url: String) -> RemoteDownloadFuture<'_>;
}
