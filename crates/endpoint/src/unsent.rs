use std::collections::BTreeMap;

use super::{Endpoint, Link};

#[derive(Default)]
struct Queued {
    bytes: Vec<u8>,
    taken: usize,
}

#[derive(Default)]
pub struct Unsent {
    links: BTreeMap<u32, BTreeMap<u32, Queued>>,
    pub moved: u64,
}

impl Unsent {
    pub fn send(
        &mut self,
        endpoint: &mut Endpoint,
        link: Link,
        stream: u32,
        mut bytes: Vec<u8>,
    ) -> bool {
        let Some(queued) = self
            .links
            .get_mut(&link.0)
            .map(|streams| streams.entry(stream).or_default())
        else {
            return false;
        };
        if queued.taken < queued.bytes.len() {
            if queued.taken * 2 >= queued.bytes.len() {
                self.moved += (queued.bytes.len() - queued.taken) as u64;
                queued.bytes.drain(..queued.taken);
                queued.taken = 0;
            }
            self.moved += bytes.len() as u64;
            queued.bytes.append(&mut bytes);
            return false;
        }
        let taken = endpoint.send(link, stream, &bytes);
        if taken < bytes.len() {
            *queued = Queued { bytes, taken };
            return false;
        }
        true
    }

    pub fn opened(&mut self, link: Link) {
        self.links.entry(link.0).or_default();
    }

    pub fn writable(&mut self, endpoint: &mut Endpoint, link: Link, stream: u32) -> bool {
        let Some(queued) = self
            .links
            .get_mut(&link.0)
            .and_then(|streams| streams.get_mut(&stream))
        else {
            return false;
        };
        if queued.taken == queued.bytes.len() {
            return false;
        }
        queued.taken += endpoint.send(link, stream, &queued.bytes[queued.taken..]);
        if queued.taken < queued.bytes.len() {
            return false;
        }
        *queued = Queued::default();
        true
    }

    pub fn ended(&mut self, link: Link) {
        self.links.remove(&link.0);
    }
}
