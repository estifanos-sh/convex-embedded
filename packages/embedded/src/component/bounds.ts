import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";

/** The bounds one request may ask of the component, sized to what one transaction can read. */
export const MAX_ROWS = 1_024;
export const MAX_MATERIALIZE_ROWS = 128;
export const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
export const MAX_MERGE_FIELDS_PER_ROW = 64;
/** One field's causal base — its checkpoint and the tail past it — as one transaction imports it. */
export const MAX_SOURCE_BYTES = WIRE_CHECKPOINT_MAX_BYTES;
export const MAX_SOURCE_EFFECTS = Math.min(MAX_SOURCE_BYTES / 1024, 8192 - 1);
export const MAX_SOURCE_CHECKPOINT_CHUNKS = WIRE_CHECKPOINT_MAX_BYTES / WIRE_BLOB_CHUNK_BYTES;
/**
 * The least history a field folds past its newest state image before another is written. A new
 * image is due once the history folded since the last is at least that image's size and this, so
 * writing images costs the history once over, and a pull reads an image and at most that much
 * history past it.
 */
export const IMAGE_FLOOR_BYTES = 64 * 1024;
