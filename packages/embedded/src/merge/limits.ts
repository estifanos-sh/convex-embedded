/**
 * What one merge field's row projection may hold: a Convex document's bounds, which the field's
 * projection must fit alone. Both engines refuse an update that would cross one as `limitExceeded`
 * (`crates/storage/src/field/limits.rs` is the device's).
 */
export const MAX_OBJECT_FIELDS = 1024;
export const MAX_ARRAY_ITEMS = 8192;
export const MAX_PROJECTION_BYTES = 1 << 20;

const utf8 = new TextEncoder();

/** A value's size as a projection measures it, added one node at a time. */
export class Size {
  bytes = 0;

  /** Adds what `value` holds itself: an object's keys are added by {@link key}, its entries apart. */
  node(value: unknown): void {
    if (Array.isArray(value)) this.bytes += 2 + value.length;
    else if (value instanceof ArrayBuffer || ArrayBuffer.isView(value))
      this.bytes += Math.ceil(value.byteLength / 3) * 4 + 2;
    else if (typeof value === "object" && value !== null) this.bytes += 2;
    else if (typeof value === "string") this.bytes += utf8.encode(JSON.stringify(value)).length;
    else this.bytes += String(value).length;
  }

  key(key: string): void {
    this.bytes += utf8.encode(key).length + 4;
  }

  get fits(): boolean {
    return this.bytes <= MAX_PROJECTION_BYTES;
  }
}

/** Whether a projected value fits every bound. */
export function fits(value: unknown): boolean {
  const size = new Size();
  const stack: unknown[] = [value];
  while (stack.length > 0) {
    const next = stack.pop();
    size.node(next);
    if (Array.isArray(next)) {
      if (next.length > MAX_ARRAY_ITEMS) return false;
      stack.push(...next);
    } else if (
      typeof next === "object" &&
      next !== null &&
      !(next instanceof ArrayBuffer || ArrayBuffer.isView(next))
    ) {
      const entries = Object.entries(next);
      if (entries.length > MAX_OBJECT_FIELDS) return false;
      for (const [key, item] of entries) {
        size.key(key);
        stack.push(item);
      }
    }
    if (!size.fits) return false;
  }
  return true;
}
