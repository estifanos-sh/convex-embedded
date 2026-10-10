import { CommitTsPlaceholder, getConvexSize, getDocumentSize } from "convex/values";

/** convex-backend `crates/common/src/document.rs` `MAX_USER_SIZE`. */
export const MAX_DOCUMENT_BYTES = 1 << 20;

/**
 * What a document's `_id` and `_creationTime` add to it, as convex-js `getDocumentSize` counts
 * them for a document that does not hold them yet: a hosted id of 32 characters, as most tables'
 * are, since a device's own ids are not the ones the deployment will store.
 */
const SYSTEM_BYTES = getDocumentSize({}) - getConvexSize({});
const ID_BYTES = getDocumentSize({ _creationTime: 0 }) - getConvexSize({ _creationTime: 0 });

const UNITS = ["B", "KiB", "MiB", "GiB"] as const;

/**
 * A document's size as Convex measures it (convex-backend `crates/value/src/size.rs`, convex-js
 * `getConvexSize`), added one node at a time as a walk visits them.
 */
export class DocumentSize {
  bytes = 0;

  /** Adds what `value` holds itself: an object's keys are added by {@link key}, its entries apart. */
  node(value: unknown): void {
    switch (typeof value) {
      case "boolean":
        this.bytes += 1;
        return;
      case "number":
      case "bigint":
        this.bytes += 9;
        return;
      case "string":
        this.bytes += 2 + DocumentSize.utf8(value);
        return;
    }
    if (value === null) this.bytes += 1;
    else if (value instanceof ArrayBuffer) this.bytes += 2 + value.byteLength;
    else if (value instanceof CommitTsPlaceholder) this.bytes += 9;
    else this.bytes += 2;
  }

  key(key: string): void {
    this.bytes += DocumentSize.utf8(key) + 1;
  }

  /** The stored document's size: what the walk measured, with `_id` and `_creationTime`. */
  get document(): number {
    return this.bytes + SYSTEM_BYTES;
  }

  /**
   * The size of `row` stored as a document: its own `_id` and `_creationTime` when it holds them,
   * else what {@link document} counts for each. Walked without recursion.
   */
  static measure(row: Record<string, unknown>): number {
    const size = new DocumentSize();
    const stack: unknown[] = [row];
    while (stack.length > 0) {
      const next = stack.pop();
      size.node(next);
      if (Array.isArray(next)) stack.push(...next);
      else if (
        typeof next === "object" &&
        next !== null &&
        !(next instanceof ArrayBuffer) &&
        !(next instanceof CommitTsPlaceholder)
      ) {
        for (const [key, entry] of Object.entries(next)) {
          if (entry === undefined) continue;
          size.key(key);
          stack.push(entry);
        }
      }
    }
    if (row._id === undefined) size.bytes += ID_BYTES;
    if (row._creationTime === undefined) size.bytes += SYSTEM_BYTES - ID_BYTES;
    return size.bytes;
  }

  /** Convex's refusal of a stored document `bytes` long, or `undefined` when it fits. */
  static refusal(bytes: number): string | undefined {
    if (bytes <= MAX_DOCUMENT_BYTES) return undefined;
    return `Value is too large (${DocumentSize.format(bytes)} > maximum size ${DocumentSize.format(MAX_DOCUMENT_BYTES)})`;
  }

  /** `humansize`'s `BINARY` format, which the deployment's refusal prints sizes in. */
  private static format(bytes: number): string {
    let size = bytes;
    let unit = 0;
    while (size >= 1024 && unit < UNITS.length - 1) {
      size /= 1024;
      unit += 1;
    }
    return `${size.toFixed(Number.isInteger(size) ? 0 : 2)} ${UNITS[unit]}`;
  }

  /** The UTF-8 length of well-formed text, counted from its code units. */
  private static utf8(text: string): number {
    let bytes = 0;
    for (let at = 0; at < text.length; at += 1) {
      const unit = text.charCodeAt(at);
      if (unit < 0x80) bytes += 1;
      else if (unit < 0x800) bytes += 2;
      else if (unit >= 0xd800 && unit <= 0xdbff) {
        bytes += 4;
        at += 1;
      } else bytes += 3;
    }
    return bytes;
  }
}
