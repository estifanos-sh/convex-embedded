/**
 * What one merge field's row projection may hold: a Convex document's bounds, which the field's
 * projection must fit alone. Both engines refuse an update that would cross one as `limitExceeded`
 * (`crates/storage/src/field/limits.rs` is the device's).
 */
export const MAX_OBJECT_FIELDS = 1024;
export const MAX_ARRAY_ITEMS = 8192;
export const MAX_PROJECTION_BYTES = 1 << 20;

const utf8 = new TextEncoder();

/** Whether a projected value fits every bound. */
export function fits(value: unknown): boolean {
  let bytes = 0;
  const stack: unknown[] = [value];
  while (stack.length > 0) {
    const next = stack.pop();
    if (Array.isArray(next)) {
      if (next.length > MAX_ARRAY_ITEMS) return false;
      bytes += 2 + next.length;
      stack.push(...next);
    } else if (next instanceof ArrayBuffer) {
      bytes += Math.ceil(next.byteLength / 3) * 4 + 2;
    } else if (typeof next === "object" && next !== null) {
      const entries = Object.entries(next);
      if (entries.length > MAX_OBJECT_FIELDS) return false;
      bytes += 2;
      for (const [key, item] of entries) {
        bytes += utf8.encode(key).length + 4;
        stack.push(item);
      }
    } else if (typeof next === "string") {
      bytes += utf8.encode(JSON.stringify(next)).length;
    } else {
      bytes += String(next).length;
    }
    if (bytes > MAX_PROJECTION_BYTES) return false;
  }
  return true;
}
