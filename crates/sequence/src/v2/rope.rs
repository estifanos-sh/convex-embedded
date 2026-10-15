//! The visible text a text keeps beside its order: its scalars in chunks, in the run tree
//! (`crate::tree`), positions counted in scalars. Typing appends to the chunk it continues, and a
//! version shares every chunk it does not change, as the order tree does.

use crate::tree::{At, Total, Tree, Unit, Write};

/// Bytes a chunk grows to before a run of text starts another.
const BYTES: usize = 512;

/// A chunk of text and its scalars.
#[derive(Clone, Debug)]
pub struct Chunk {
    text: String,
    len: u32,
}

impl Total for u64 {
    const ZERO: Self = 0;

    fn add(&mut self, other: &Self) {
        *self += *other;
    }

    fn items(&self) -> u64 {
        *self
    }
}

impl Unit for Chunk {
    type Key = u32;
    type Sum = u64;
    type Tag = ();
    type Layout = crate::shared::Shared;
    // A version that writes a chunk copies its leaf's chunks: few, so a fold over a shared
    // version copies little.
    const CAP: usize = 16;
    const TAGGED: bool = false;
    const INDEXED: bool = false;

    fn key(&self) -> u32 {
        0
    }

    fn last(&self) -> u32 {
        0
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, _key: &u32) -> Option<u32> {
        None
    }

    fn split(&mut self, at: u32) -> Self {
        let cut = self.byte(at);
        let tail = Self {
            text: self.text[cut..].to_owned(),
            len: self.len - at,
        };
        self.text.truncate(cut);
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        self.text.len() + next.text.len() <= BYTES
    }

    fn absorb(&mut self, next: &Self) {
        self.text.push_str(&next.text);
        self.len += next.len;
    }

    fn sum(&self) -> u64 {
        u64::from(self.len)
    }
}

impl Chunk {
    /// The byte offset of scalar `at`: the scalar itself in a chunk of one byte a scalar.
    fn byte(&self, at: u32) -> usize {
        if self.text.len() == self.len as usize {
            return (at as usize).min(self.text.len());
        }
        self.text
            .char_indices()
            .nth(at as usize)
            .map_or(self.text.len(), |(byte, _)| byte)
    }
}

#[derive(Clone)]
pub struct Rope {
    tree: Tree<Chunk>,
}

impl Default for Rope {
    fn default() -> Self {
        Self { tree: Tree::new() }
    }
}

impl std::fmt::Debug for Rope {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Rope").field("len", &self.len()).finish()
    }
}

impl Rope {
    #[must_use]
    pub fn len(&self) -> u64 {
        self.tree.total()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Put `text` before scalar `at`: into the chunk that holds the place while it has room, as a
    /// chunk of its own otherwise.
    pub fn insert(&mut self, at: u64, text: &str) {
        if text.is_empty() {
            return;
        }
        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        // The chunk holding the item before the place, and the place within it.
        let held = match at.checked_sub(1) {
            Some(before) => match self.tree.seek(&|sum| *sum, before) {
                Some(found) => Some(At {
                    item: found.at.item + 1,
                    ..found.at
                }),
                None => return,
            },
            None => None,
        };
        if let Some(place) = held {
            if self.tree.span(place).text.len() + text.len() <= BYTES {
                self.tree.widen(
                    place,
                    &mut |chunk| {
                        let cut = chunk.byte(place.item);
                        chunk.text.insert_str(cut, text);
                        chunk.len += len;
                    },
                    u64::from(len),
                );
                return;
            }
        }
        let place = held.map_or_else(
            || self.tree.start(),
            |place| {
                if place.item < self.tree.span(place).len {
                    place
                } else {
                    self.tree.past(place)
                }
            },
        );
        let chunk = Chunk {
            text: text.to_owned(),
            len,
        };
        let _: At = self.tree.insert(place, chunk);
    }

    /// Take scalars `from..to` out: from the one chunk that holds them, in place, when one does
    /// and keeps others.
    pub fn remove(&mut self, from: u64, to: u64) {
        if to <= from {
            return;
        }
        if let Some(found) = self.tree.seek(&|sum| *sum, from) {
            let count = u32::try_from(to - from).unwrap_or(u32::MAX);
            let held = self.tree.span(found.at).len;
            if found.at.item + count <= held && count < held {
                let item = found.at.item;
                self.tree.reshape(found.at, &mut |chunk| {
                    let (start, end) = (chunk.byte(item), chunk.byte(item + count));
                    chunk.text.replace_range(start..end, "");
                    chunk.len -= count;
                });
                return;
            }
        }
        self.tree.write(from, to, &mut Write::Remove);
    }

    /// Scalars `from..to`, appended to `out`.
    pub fn slice(&self, from: u64, to: u64, out: &mut String) {
        self.tree
            .each(&|sum| *sum, (from, to), &mut |chunk, (), offset, count| {
                let (start, end) = (chunk.byte(offset), chunk.byte(offset + count));
                out.push_str(&chunk.text[start..end]);
            });
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::new();
        for chunk in self.tree.spans() {
            out.push_str(&chunk.text);
        }
        out
    }
}
