use super::handles::{BLOCK, SHIFT};

/// Each handle's scalar as UTF-8, in blocks of `BLOCK` handles: a handle is found by walking at
/// most its block, and a write moves at most one block's bytes, however many handles are held. A
/// handle past the last written reads as `'\0'`.
#[derive(Default)]
pub(super) struct Scalars {
    blocks: Vec<String>,
    len: usize,
}

fn offset(block: &str, item: usize) -> usize {
    block
        .char_indices()
        .nth(item)
        .map_or(block.len(), |(at, _)| at)
}

impl Scalars {
    pub(super) const fn new() -> Self {
        Self {
            blocks: Vec::new(),
            len: 0,
        }
    }

    /// Appends `scalar` as the next handle, a new block sized for the handles up to `room`.
    fn push(&mut self, scalar: char, room: usize) {
        if self.len.is_multiple_of(BLOCK) {
            let held = (room.max(self.len + 1) - self.len).min(BLOCK);
            self.blocks.push(String::with_capacity(held));
        }
        if let Some(last) = self.blocks.last_mut() {
            last.push(scalar);
            self.len += 1;
        }
    }

    /// Handle `node`'s scalar set to `scalar`, the handles before it filled with `'\0'` and new
    /// blocks sized for the handles up to `room`.
    pub(super) fn set(&mut self, node: u32, scalar: char, room: usize) {
        let node = node as usize;
        while self.len < node {
            self.push('\0', room);
        }
        if node == self.len {
            self.push(scalar, room);
            return;
        }
        let block = &mut self.blocks[node >> SHIFT];
        let from = offset(block, node & (BLOCK - 1));
        let to = from + block[from..].chars().next().map_or_default(char::len_utf8);
        block.replace_range(from..to, scalar.encode_utf8(&mut [0; 4]));
    }

    /// Handles `start..` set to the scalars of `text`, in order.
    pub(super) fn write(&mut self, start: u32, text: &str) {
        let room = start as usize + text.chars().count();
        for (node, scalar) in (start..).zip(text.chars()) {
            self.set(node, scalar, room);
        }
    }

    pub(super) const fn reader(&self) -> Read<'_> {
        Read {
            scalars: self,
            next: None,
        }
    }
}

/// A reader of handles' scalars that keeps its place: the handle after or before the last one
/// read costs one scalar, any other a walk of its block.
pub(super) struct Read<'a> {
    scalars: &'a Scalars,
    next: Option<(usize, usize)>,
}

impl Read<'_> {
    pub(super) fn get(&mut self, node: u32) -> char {
        let node = node as usize;
        let Some(block) = self.scalars.blocks.get(node >> SHIFT) else {
            return '\0';
        };
        let item = node & (BLOCK - 1);
        let at = match self.next {
            Some((held, at)) if held == node => at,
            Some((held, at)) if held == node + 2 && item + 1 < BLOCK && at > 0 => {
                let back = |at: usize| {
                    block[..at]
                        .chars()
                        .next_back()
                        .map_or_default(char::len_utf8)
                };
                let start = at - back(at);
                start - back(start)
            }
            _ => offset(block, item),
        };
        let scalar = block[at..].chars().next().unwrap_or('\0');
        let past = at + scalar.len_utf8();
        self.next = Some(if item + 1 == BLOCK {
            (node + 1, 0)
        } else {
            (node + 1, past)
        });
        scalar
    }
}
