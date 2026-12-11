//! docs/spec/sync/link.yaml, Chunked

use crate::{RemoteError, RemoteResult, sync::ServerMessage};

#[derive(Debug)]
struct Assembly {
    /// docs/spec/sync/link.yaml, Chunked
    assembled: String,
    parts: u32,
    total_parts: u32,
    transition_id: String,
}

/// docs/spec/sync/link.yaml, Chunked
#[derive(Debug, Default)]
pub(crate) struct TransitionChunkDecoder {
    pending: Option<Assembly>,
}

impl TransitionChunkDecoder {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// docs/spec/sync/link.yaml, Chunked
    pub(crate) fn reset(&mut self) {
        self.pending = None;
    }

    /// docs/spec/sync/link.yaml, Chunked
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
