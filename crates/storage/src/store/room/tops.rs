//! docs/spec/sync/peers.yaml, Headed, Observed

use sequence::room::{Author, Reference};

/// docs/spec/sync/peers.yaml, Headed
#[derive(Default)]
pub(super) struct Tops {
    pub(super) first: Option<Reference>,
    pub(super) second: Option<Reference>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(super) sourced: [bool; 2],
}

impl Tops {
    pub(super) fn source(&mut self, reference: Reference) {
        self.offer(reference);
        for (at, top) in [self.first, self.second].iter().enumerate() {
            if top.is_some_and(|top| top.digest == reference.digest)
                && let Some(sourced) = self.sourced.get_mut(at)
            {
                *sourced = true;
            }
        }
    }

    pub(super) fn sourced(&self, digest: &[u8; 32]) -> bool {
        [self.first, self.second]
            .iter()
            .zip(self.sourced)
            .any(|(top, sourced)| sourced && top.is_some_and(|top| top.digest == *digest))
    }

    pub(super) fn offer(&mut self, reference: Reference) {
        let held = self.held();
        self.place(reference);
        self.follow(held);
    }

    fn held(&self) -> [(Option<[u8; 32]>, bool); 2] {
        [
            (self.first.map(|top| top.digest), self.sourced[0]),
            (self.second.map(|top| top.digest), self.sourced[1]),
        ]
    }

    fn follow(&mut self, held: [(Option<[u8; 32]>, bool); 2]) {
        self.sourced = [self.first, self.second].map(|top| {
            top.is_some_and(|top| {
                held.iter()
                    .any(|(digest, sourced)| *sourced && *digest == Some(top.digest))
            })
        });
    }

    pub(super) fn place(&mut self, reference: Reference) {
        let deeper = |held: Option<Reference>| held.is_none_or(|held| held.depth < reference.depth);
        if self
            .first
            .is_some_and(|first| first.author == reference.author)
        {
            if deeper(self.first) {
                self.first = Some(reference);
            }
        } else if deeper(self.first) {
            self.second = self.first.replace(reference);
        } else if deeper(self.second) {
            self.second = Some(reference);
        }
    }

    pub(super) fn cut(&mut self, author: Author, cut: u32) {
        let held = self.held();
        let kept =
            |held: Option<Reference>| held.filter(|held| held.author != author || held.turn < cut);
        self.first = kept(self.first);
        self.second = kept(self.second);
        if self.first.is_none() {
            self.first = self.second.take();
        }
        self.follow(held);
    }

    pub(super) fn other(&self, me: Author) -> Option<Reference> {
        self.first
            .filter(|first| first.author != me)
            .or_else(|| self.second.filter(|second| second.author != me))
    }
}
