//! The bytes a host was handed for a link that its stream's flow control has not taken yet, as
//! every host holds them: a send while some wait joins them, so the stream takes every send whole
//! and in order (an acceptor's link has no stream until the dialer's first bytes open it), and the
//! host reports the link writable only once its stream took all of them, the event the link
//! machine hands the link its next bytes on. A link is held from its `Opened` to its `Ended`, and
//! a send to one that ended is dropped: the core hears its `Ended`, and the endpoint hands its
//! slot to a later link, whose stream must not begin with these bytes.

use std::collections::BTreeMap;

use super::{Endpoint, Link};

/// What waits for a link: `bytes`, of which the stream took those before `taken`.
#[derive(Default)]
struct Waiting {
    bytes: Vec<u8>,
    taken: usize,
}

#[derive(Default)]
pub struct Unsent {
    /// Each open link with the bytes each of its streams has not taken yet, none while a stream
    /// took them all.
    links: BTreeMap<u32, BTreeMap<u32, Waiting>>,
    /// Bytes this moved inside its buffers: shifted to reclaim what a stream took, or copied to
    /// join a waiting send.
    pub moved: u64,
}

impl Unsent {
    /// Writes `bytes` to `link`'s stream `stream` behind any still waiting for it; answers whether
    /// the stream took all of them, when the host reports it writable. A link that is not open
    /// takes none.
    pub fn send(
        &mut self,
        endpoint: &mut Endpoint,
        link: Link,
        stream: u32,
        mut bytes: Vec<u8>,
    ) -> bool {
        let Some(waiting) = self
            .links
            .get_mut(&link.0)
            .map(|streams| streams.entry(stream).or_default())
        else {
            return false;
        };
        if waiting.taken < waiting.bytes.len() {
            if waiting.taken * 2 >= waiting.bytes.len() {
                self.moved += (waiting.bytes.len() - waiting.taken) as u64;
                waiting.bytes.drain(..waiting.taken);
                waiting.taken = 0;
            }
            self.moved += bytes.len() as u64;
            waiting.bytes.append(&mut bytes);
            return false;
        }
        let taken = endpoint.send(link, stream, &bytes);
        if taken < bytes.len() {
            *waiting = Waiting { bytes, taken };
            return false;
        }
        true
    }

    /// `link` opened: sends to it are written from now until it ends.
    pub fn opened(&mut self, link: Link) {
        self.links.entry(link.0).or_default();
    }

    /// The endpoint's `Writable` for `link`'s stream `stream`: what waits for it is written;
    /// answers whether the stream took all of it. A stream nothing waited for answers `false`: the
    /// host told it writable when its last send went whole.
    pub fn writable(&mut self, endpoint: &mut Endpoint, link: Link, stream: u32) -> bool {
        let Some(waiting) = self
            .links
            .get_mut(&link.0)
            .and_then(|streams| streams.get_mut(&stream))
        else {
            return false;
        };
        if waiting.taken == waiting.bytes.len() {
            return false;
        }
        waiting.taken += endpoint.send(link, stream, &waiting.bytes[waiting.taken..]);
        if waiting.taken < waiting.bytes.len() {
            return false;
        }
        *waiting = Waiting::default();
        true
    }

    /// `link` ended: what waited for it goes with it.
    pub fn ended(&mut self, link: Link) {
        self.links.remove(&link.0);
    }
}
