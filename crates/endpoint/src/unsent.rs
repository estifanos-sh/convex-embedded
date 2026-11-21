//! The bytes a host was handed for a link that its stream's flow control has not taken yet, as
//! every host holds them: a send while some wait joins them, so the stream takes every send whole
//! and in order (an acceptor's link has no stream until the dialer's first bytes open it), and the
//! host reports the link writable only once its stream took all of them, the event the link
//! machine hands the link its next bytes on.

use std::collections::BTreeMap;

use super::{Endpoint, Link};

#[derive(Default)]
pub struct Unsent {
    links: BTreeMap<u32, Vec<u8>>,
}

impl Unsent {
    /// Writes `bytes` to `link` behind any still waiting for it; answers whether its stream took
    /// all of them, when the host reports the link writable.
    pub fn send(&mut self, endpoint: &mut Endpoint, link: Link, mut bytes: Vec<u8>) -> bool {
        if let Some(waiting) = self.links.get_mut(&link.0) {
            waiting.append(&mut bytes);
            return false;
        }
        let written = endpoint.send(link, &bytes);
        if written < bytes.len() {
            bytes.drain(..written);
            self.links.insert(link.0, bytes);
            return false;
        }
        true
    }

    /// The endpoint's `Writable` for `link`: what waits for it is written; answers whether its
    /// stream took all of it. A link nothing waited for answers `false`: the host told it
    /// writable when its last send went whole.
    pub fn writable(&mut self, endpoint: &mut Endpoint, link: Link) -> bool {
        self.links
            .remove(&link.0)
            .is_some_and(|bytes| self.send(endpoint, link, bytes))
    }

    /// `link` ended: what waited for it goes with it.
    pub fn ended(&mut self, link: Link) {
        self.links.remove(&link.0);
    }
}
