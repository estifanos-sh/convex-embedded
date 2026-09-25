//! Reassembly of chunked `Transition` frames, scoped to one WebSocket connection.
//!
//! A deployment may split a single `Transition` across several `TransitionChunk` frames. The sync
//! client rejects a raw chunk outright, so the transport joins the sequence and hands the actor the
//! `Transition` the protocol promises.

use convex_sync_types::ServerMessage as SyncServerMessage;

use crate::{transport::ServerMessage, RemoteError, RemoteResult};

/// Largest raw frame, and largest assembled `Transition`, in bytes.
const MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// Largest number of parts one `Transition` may be split into.
const TOTAL_PARTS: u32 = 256;

const INPUT_LIMIT: &str = "websocket transport input limit exceeded";

#[derive(Debug)]
struct Pending {
    bytes: usize,
    parts: Vec<String>,
    total_parts: u32,
    transition_id: String,
}

/// Joins `TransitionChunk` frames for the lifetime of one WebSocket connection.
#[derive(Debug, Default)]
pub(crate) struct TransitionChunkDecoder {
    pending: Option<Pending>,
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
    /// is no message for the actor yet.
    pub(crate) fn accept(&mut self, raw: &str) -> RemoteResult<Option<ServerMessage>> {
        let decoded = self.decode(raw);
        if decoded.is_err() {
            self.pending = None;
        }
        decoded
    }

    fn decode(&mut self, raw: &str) -> RemoteResult<Option<ServerMessage>> {
        if raw.len() > MESSAGE_BYTES {
            return Err(RemoteError::protocol(INPUT_LIMIT));
        }
        match decode_frame(raw)? {
            SyncServerMessage::TransitionChunk {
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
        let next_part = self.pending.as_ref().map_or(Ok(0), |pending| {
            u32::try_from(pending.parts.len()).map_err(|_| RemoteError::protocol(INPUT_LIMIT))
        })?;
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
        if total_parts > TOTAL_PARTS {
            return Err(RemoteError::protocol(INPUT_LIMIT));
        }
        let pending = self.pending.get_or_insert_with(|| Pending {
            bytes: 0,
            parts: Vec::new(),
            total_parts,
            transition_id: transition_id.to_owned(),
        });
        if pending.bytes + chunk.len() > MESSAGE_BYTES {
            return Err(RemoteError::protocol(INPUT_LIMIT));
        }
        pending.bytes += chunk.len();
        pending.parts.push(chunk);
        if u32::try_from(pending.parts.len()).is_ok_and(|parts| parts < total_parts) {
            return Ok(None);
        }
        let assembled = pending.parts.concat();
        self.pending = None;
        match decode_frame(&assembled)? {
            message @ SyncServerMessage::Transition { .. } => Ok(Some(message)),
            other => Err(RemoteError::Protocol(format!(
                "expected Transition after assembling chunks, got {}",
                frame_name(&other)
            ))),
        }
    }
}

/// Parse one text frame into the protocol message it carries.
fn decode_frame(raw: &str) -> RemoteResult<ServerMessage> {
    let json: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| RemoteError::Protocol(e.to_string()))?;
    json.try_into()
        .map_err(|e: anyhow::Error| RemoteError::Protocol(e.to_string()))
}

const fn frame_name(message: &ServerMessage) -> &'static str {
    match message {
        SyncServerMessage::Transition { .. } => "Transition",
        SyncServerMessage::TransitionChunk { .. } => "TransitionChunk",
        SyncServerMessage::MutationResponse { .. } => "MutationResponse",
        SyncServerMessage::ActionResponse { .. } => "ActionResponse",
        SyncServerMessage::AuthError { .. } => "AuthError",
        SyncServerMessage::FatalError { .. } => "FatalError",
        SyncServerMessage::Ping => "Ping",
    }
}

#[cfg(test)]
mod tests {
    use convex_sync_types::{ServerMessage as SyncServerMessage, StateVersion, Timestamp};

    use super::{TransitionChunkDecoder, MESSAGE_BYTES, TOTAL_PARTS};
    use crate::transport::ServerMessage;

    /// The exact frame a deployment sends when it does not chunk, so a reassembled sequence can be
    /// compared against it rather than against a hand-written approximation.
    fn transition_frame() -> String {
        let message: ServerMessage = SyncServerMessage::Transition {
            start_version: StateVersion::initial(),
            end_version: StateVersion {
                query_set: 1,
                identity: 0,
                ts: Timestamp::MIN,
            },
            modifications: Vec::new(),
            client_clock_skew: Some(3),
            server_ts: None,
        };
        serde_json::Value::from(message).to_string()
    }

    fn chunk_frame(chunk: &str, part_number: u32, total_parts: u32, transition_id: &str) -> String {
        serde_json::json!({
            "type": "TransitionChunk",
            "chunk": chunk,
            "partNumber": part_number,
            "totalParts": total_parts,
            "transitionId": transition_id,
        })
        .to_string()
    }

    fn split(text: &str, width: usize) -> Vec<String> {
        text.as_bytes()
            .chunks(width)
            .map(|piece| String::from_utf8(piece.to_vec()).unwrap())
            .collect()
    }

    fn feed(
        decoder: &mut TransitionChunkDecoder,
        pieces: &[String],
        transition_id: &str,
    ) -> Option<ServerMessage> {
        let total = u32::try_from(pieces.len()).unwrap();
        let mut assembled = None;
        for (index, piece) in pieces.iter().enumerate() {
            let part = u32::try_from(index).unwrap();
            assembled = decoder
                .accept(&chunk_frame(piece, part, total, transition_id))
                .unwrap();
        }
        assembled
    }

    #[test]
    fn a_whole_frame_passes_straight_through() {
        let frame = transition_frame();
        let mut decoder = TransitionChunkDecoder::new();
        assert!(matches!(
            decoder.accept(&frame).unwrap(),
            Some(SyncServerMessage::Transition { .. })
        ));
    }

    #[test]
    fn ordered_chunks_join_into_the_transition_the_actor_expects() {
        let frame = transition_frame();
        let pieces = split(&frame, frame.len().div_ceil(3));
        let mut decoder = TransitionChunkDecoder::new();
        assert_eq!(
            feed(&mut decoder, &pieces, "t1"),
            TransitionChunkDecoder::new().accept(&frame).unwrap()
        );
    }

    /// A reassembled `Transition` equals the same `Transition` delivered whole, at every split
    /// width the deployment could choose.
    #[test]
    fn a_reassembled_transition_equals_the_same_message_delivered_unchunked() {
        let frame = transition_frame();
        let whole = TransitionChunkDecoder::new().accept(&frame).unwrap();
        for width in 1..=frame.len() {
            let mut decoder = TransitionChunkDecoder::new();
            let pieces = split(&frame, width);
            assert_eq!(
                feed(&mut decoder, &pieces, "t1"),
                whole,
                "chunks of {width} bytes"
            );
        }
    }

    #[test]
    fn an_out_of_order_chunk_is_rejected() {
        let mut decoder = TransitionChunkDecoder::new();
        decoder.accept(&chunk_frame("a", 0, 3, "t1")).unwrap();
        assert!(decoder.accept(&chunk_frame("c", 2, 3, "t1")).is_err());
    }

    #[test]
    fn a_chunk_from_another_transition_is_rejected() {
        let mut decoder = TransitionChunkDecoder::new();
        decoder.accept(&chunk_frame("a", 0, 2, "t1")).unwrap();
        assert!(decoder.accept(&chunk_frame("b", 1, 2, "t2")).is_err());
    }

    #[test]
    fn a_whole_message_clears_an_incomplete_chunk_sequence() {
        let mut decoder = TransitionChunkDecoder::new();
        decoder.accept(&chunk_frame("a", 0, 2, "t1")).unwrap();
        decoder.accept(r#"{"type":"Ping"}"#).unwrap();
        assert!(decoder.accept(&chunk_frame("b", 1, 2, "t1")).is_err());
    }

    #[test]
    fn chunks_that_do_not_assemble_to_a_transition_are_rejected() {
        let mut decoder = TransitionChunkDecoder::new();
        let error = decoder
            .accept(&chunk_frame(r#"{"type":"Ping"}"#, 0, 1, "t1"))
            .unwrap_err();
        assert!(error.to_string().contains("expected Transition"));
    }

    #[test]
    fn an_excessive_chunk_count_is_rejected_before_any_part_is_retained() {
        let mut decoder = TransitionChunkDecoder::new();
        let error = decoder
            .accept(&chunk_frame("a", 0, TOTAL_PARTS + 1, "t1"))
            .unwrap_err();
        assert!(error.to_string().contains("input limit"));
    }

    #[test]
    fn an_assembled_size_over_the_message_ceiling_is_rejected() {
        let mut decoder = TransitionChunkDecoder::new();
        let half = "a".repeat(MESSAGE_BYTES / 2 + 1);
        decoder.accept(&chunk_frame(&half, 0, 3, "t1")).unwrap();
        let error = decoder.accept(&chunk_frame(&half, 1, 3, "t1")).unwrap_err();
        assert!(error.to_string().contains("input limit"));
    }

    #[test]
    fn an_oversized_raw_frame_is_rejected() {
        let mut decoder = TransitionChunkDecoder::new();
        let error = decoder.accept(&"a".repeat(MESSAGE_BYTES + 1)).unwrap_err();
        assert!(error.to_string().contains("input limit"));
    }

    /// Each ceiling admits exactly its own size: a frame, an assembly and a part count at the
    /// limit are judged on their content, never refused as over it.
    #[test]
    fn a_raw_frame_at_the_message_ceiling_is_not_over_it() {
        let mut decoder = TransitionChunkDecoder::new();
        let error = decoder.accept(&"a".repeat(MESSAGE_BYTES)).unwrap_err();
        assert!(!error.to_string().contains("input limit"));
    }

    #[test]
    fn chunks_assembling_to_the_message_ceiling_are_not_over_it() {
        let mut decoder = TransitionChunkDecoder::new();
        let half = "a".repeat(MESSAGE_BYTES / 2);
        decoder.accept(&chunk_frame(&half, 0, 3, "t1")).unwrap();
        decoder.accept(&chunk_frame(&half, 1, 3, "t1")).unwrap();
        let error = decoder.accept(&chunk_frame("", 2, 3, "t1")).unwrap_err();
        assert!(!error.to_string().contains("input limit"));
    }

    #[test]
    fn two_small_chunks_sum_their_sizes() {
        let mut decoder = TransitionChunkDecoder::new();
        let part = "a".repeat(5_000);
        decoder.accept(&chunk_frame(&part, 0, 3, "t1")).unwrap();
        assert!(decoder
            .accept(&chunk_frame(&part, 1, 3, "t1"))
            .unwrap()
            .is_none());
    }

    #[test]
    fn the_largest_part_count_is_admitted() {
        let mut decoder = TransitionChunkDecoder::new();
        assert!(decoder
            .accept(&chunk_frame("a", 0, TOTAL_PARTS, "t1"))
            .unwrap()
            .is_none());
    }

    #[test]
    fn a_rejected_chunk_leaves_nothing_behind_for_the_next_sequence() {
        let frame = transition_frame();
        let mut decoder = TransitionChunkDecoder::new();
        decoder.accept(&chunk_frame("a", 0, 3, "t1")).unwrap();
        assert!(decoder.accept(&chunk_frame("c", 2, 3, "t1")).is_err());
        assert_eq!(
            feed(&mut decoder, &split(&frame, frame.len().div_ceil(2)), "t2"),
            TransitionChunkDecoder::new().accept(&frame).unwrap()
        );
    }

    /// The reset contract: a sequence the dropped connection began must not continue into the one
    /// that replaces it. Without the reset these two halves splice into a message no deployment
    /// ever sent.
    #[test]
    fn a_reset_refuses_to_splice_a_dropped_connections_parts_onto_the_next_connections() {
        let frame = transition_frame();
        let stale = split(&frame, frame.len().div_ceil(2));
        let mut decoder = TransitionChunkDecoder::new();
        decoder.accept(&chunk_frame(&stale[0], 0, 2, "t1")).unwrap();

        decoder.reset();

        assert!(decoder.accept(&chunk_frame(&stale[1], 1, 2, "t1")).is_err());
    }

    /// The other half of the reset contract: the replacement connection's own sequence must start
    /// cleanly, which a leftover part number would deny it.
    #[test]
    fn a_reset_lets_the_next_connection_start_its_own_chunk_sequence() {
        let frame = transition_frame();
        let mut decoder = TransitionChunkDecoder::new();
        decoder
            .accept(&chunk_frame("{\"type\":\"Pi", 0, 3, "dropped"))
            .unwrap();
        decoder
            .accept(&chunk_frame("ng\",\"stale\":", 1, 3, "dropped"))
            .unwrap();

        decoder.reset();

        assert_eq!(
            feed(
                &mut decoder,
                &split(&frame, frame.len().div_ceil(2)),
                "fresh"
            ),
            TransitionChunkDecoder::new().accept(&frame).unwrap()
        );
    }
}
