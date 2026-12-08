//! Reassembly of chunked `Transition` frames, scoped to one WebSocket connection.
//!
//! A deployment may split a single `Transition` across several `TransitionChunk` frames. The sync
//! client rejects a raw chunk outright, so the transport joins the sequence and hands the driver the
//! `Transition` the protocol promises.

use crate::{RemoteError, RemoteResult, sync::ServerMessage};

#[derive(Debug)]
struct Assembly {
    /// The parts joined so far, and how many.
    assembled: String,
    parts: u32,
    total_parts: u32,
    transition_id: String,
}

/// Joins `TransitionChunk` frames for the lifetime of one WebSocket connection.
#[derive(Debug, Default)]
pub(crate) struct TransitionChunkDecoder {
    pending: Option<Assembly>,
}

impl TransitionChunkDecoder {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Drop any partially assembled `Transition`.
    ///
    /// A chunk sequence belongs to the connection that began it. Parts left over from a dropped
    /// connection would splice into the next connection's frames and assemble a message the
    /// deployment never sent, so every host must call this on connect, on transport error, and on
    /// close.
    pub(crate) fn reset(&mut self) {
        self.pending = None;
    }

    /// Decode one inbound text frame.
    ///
    /// Returns `None` while a chunk sequence is still incomplete: the frame was consumed and there
    /// is no message for the driver yet.
    pub(crate) fn accept(&mut self, raw: &str) -> RemoteResult<Option<ServerMessage>> {
        let decoded = self.decode(raw);
        if decoded.is_err() {
            self.pending = None;
        }
        decoded
    }

    fn decode(&mut self, raw: &str) -> RemoteResult<Option<ServerMessage>> {
        match ServerMessage::decode(raw)? {
            ServerMessage::TransitionChunk {
                chunk,
                part_number,
                total_parts,
                transition_id,
            } => self.push(chunk, part_number, total_parts, &transition_id),
            other => {
                self.pending = None;
                Ok(Some(other))
            }
        }
    }

    fn push(
        &mut self,
        chunk: String,
        part_number: u32,
        total_parts: u32,
        transition_id: &str,
    ) -> RemoteResult<Option<ServerMessage>> {
        let next_part = self
            .pending
            .as_ref()
            .map_or_default(|pending| pending.parts);
        let continues = self.pending.as_ref().is_none_or(|pending| {
            pending.total_parts == total_parts && pending.transition_id == transition_id
        });
        if total_parts == 0 || part_number >= total_parts || part_number != next_part || !continues
        {
            return Err(RemoteError::Protocol(format!(
                "websocket received an invalid TransitionChunk: part {part_number} of \
                 {total_parts}, expected part {next_part}"
            )));
        }
        let pending = self.pending.get_or_insert_with(|| Assembly {
            assembled: String::new(),
            parts: 0,
            total_parts,
            transition_id: transition_id.to_owned(),
        });
        if pending.assembled.is_empty() {
            pending.assembled = chunk;
        } else {
            pending.assembled.push_str(&chunk);
        }
        pending.parts += 1;
        if pending.parts < total_parts {
            return Ok(None);
        }
        let Some(Assembly { assembled, .. }) = self.pending.take() else {
            return Ok(None);
        };
        match ServerMessage::decode(&assembled)? {
            message @ ServerMessage::Transition { .. } => Ok(Some(message)),
            other => Err(RemoteError::Protocol(format!(
                "expected Transition after assembling chunks, got {}",
                other.name()
            ))),
        }
    }
}
