import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";

/** The bounds one request may ask of the component, sized to what one transaction can read. */
export const MAX_CHANGES = 1_024;
export const MAX_ROWS = 1_024;
export const MAX_MATERIALIZE_ROWS = 128;
export const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
const CONVEX_TRANSACTION_BYTES = 16 * 1024 * 1024;
const MERGE_SOURCE_BYTES = (CONVEX_TRANSACTION_BYTES * 3) / 4;
const MERGE_EFFECT_ACCOUNTING_BYTES = 1024;
const CONVEX_ARRAY_ELEMENTS = 8192;
export const MAX_SOURCE_EFFECTS = Math.min(
  MERGE_SOURCE_BYTES / MERGE_EFFECT_ACCOUNTING_BYTES,
  CONVEX_ARRAY_ELEMENTS - 1,
);
export const MAX_SOURCE_BYTES = MERGE_SOURCE_BYTES;
export const MAX_SOURCE_CHECKPOINT_CHUNKS = WIRE_CHECKPOINT_MAX_BYTES / WIRE_BLOB_CHUNK_BYTES;
export const SEED_ACTOR = "73656564000000000000000000000001";
