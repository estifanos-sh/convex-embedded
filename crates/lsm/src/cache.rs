use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use crate::segment::Block;

/// Decoded segment blocks shared by every segment of one engine, bounded by the bytes they hold:
/// past the budget, the blocks decoded first are dropped first.
pub(crate) struct Cache {
    budget: usize,
    state: Mutex<Held>,
}

#[derive(Default)]
struct Held {
    blocks: HashMap<(u64, usize), Arc<Block>>,
    order: VecDeque<(u64, usize)>,
    bytes: usize,
}

impl Cache {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            state: Mutex::default(),
        }
    }

    pub(crate) fn read(&self, segment: u64, block: usize) -> Option<Arc<Block>> {
        let held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        held.blocks.get(&(segment, block)).map(Arc::clone)
    }

    pub(crate) fn write(&self, segment: u64, block: usize, decoded: &Arc<Block>) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if held
            .blocks
            .insert((segment, block), Arc::clone(decoded))
            .is_none()
        {
            held.order.push_back((segment, block));
            held.bytes += decoded.size();
        }
        while held.bytes > self.budget {
            let Some(oldest) = held.order.pop_front() else {
                break;
            };
            if let Some(dropped) = held.blocks.remove(&oldest) {
                held.bytes -= dropped.size();
            }
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
    }

    /// Drops every block of a segment the engine no longer keeps.
    pub(crate) fn delete(&self, segment: u64) {
        let mut held = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Held {
            blocks,
            order,
            bytes,
        } = &mut *held;
        blocks.retain(|(owner, _), block| {
            if *owner == segment {
                *bytes -= block.size();
            }
            *owner != segment
        });
        order.retain(|(owner, _)| *owner != segment);
    }
}
