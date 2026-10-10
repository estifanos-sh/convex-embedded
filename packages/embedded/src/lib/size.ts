import { CommitTsPlaceholder } from "convex/values";

/** convex-backend `crates/common/src/document.rs` `MAX_USER_SIZE`. */
export const MAX_DOCUMENT_BYTES = 1 << 20;

/** What `_creationTime` adds to a document: `"_creationTime"`, its terminator and a float. */
const CREATION_BYTES = 14 + 9;

const UNITS = ["B", "KiB", "MiB", "GiB"] as const;

/**
 * A document's size as Convex measures it (convex-backend `crates/value/src/size.rs`, convex-js
 * `getConvexSize`), added one node at a time as a walk visits them.
 */
export class DocumentSize {
  /**
   * The shortest hosted id, a deployment table numbered below 128 (convex-backend
   * `crates/value/src/id_v6.rs`: base32 of a one-byte varint, sixteen bytes and a two-byte
   * checksum); a longer table number spells up to 37 characters. A bound measured with it never
   * refuses what the deployment accepts.
   */
  static readonly SHORTEST_ID = 31;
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

  /**
   * The stored document's size but its `_id`: what the walk measured, with `_creationTime`. The
   * `_id` is the hosted id its table decides, {@link id}.
   */
  get document(): number {
    return this.bytes + CREATION_BYTES;
  }

  /** What an `_id` of a hosted id `length` characters long adds to a document. */
  static id(length: number): number {
    return 4 + 2 + length;
  }

  /**
   * The size of `row` stored as a document: its own `_id` and `_creationTime` when it holds them,
   * else an `_id` of a hosted id `id` characters long and a `_creationTime`. Walked without
   * recursion.
   */
  static measure(row: Record<string, unknown>, id = DocumentSize.SHORTEST_ID): number {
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
    if (row._id === undefined) size.bytes += DocumentSize.id(id);
    if (row._creationTime === undefined) size.bytes += CREATION_BYTES;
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
