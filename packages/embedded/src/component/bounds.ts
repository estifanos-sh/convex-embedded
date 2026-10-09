import { WIRE_CHECKPOINT_MAX_BYTES } from "../contract/generated";

/** The bounds one request may ask of the component, sized to what one transaction can read. */
export const MAX_MATERIALIZE_ROWS = 128;
export const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
/** One field's tail past its checkpoint, as one transaction reads it. */
export const MAX_SOURCE_BYTES = WIRE_CHECKPOINT_MAX_BYTES;
export const MAX_SOURCE_EFFECTS = Math.min(MAX_SOURCE_BYTES / 1024, 8192 - 1);
/**
 * The least history a field folds past its newest state image before another is written. A new
 * image is due once the history folded since the last is at least that image's size and this, so
 * writing images costs the history once over, and a pull reads an image and at most that much
 * history past it.
 */
export const IMAGE_FLOOR_BYTES = 64 * 1024;
/**
 * Image bytes one step of a state image's build encodes before it stops: a sixteenth of Convex's
 * 16 MiB of data read and written a transaction, so the pages a step walks, the tail it carries
 * and the chunks it writes stay well inside one, with room for the one entry a step may pass it by.
 */
export const IMAGE_SLICE_BYTES = 1024 * 1024;
/** Pages and rows one step of an image's build reads: a quarter of Convex's 4,096 index ranges. */
export const IMAGE_SLICE_PAGES = 1024;
