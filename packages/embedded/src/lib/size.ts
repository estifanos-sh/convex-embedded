import { commitTsPlaceholder } from "./commit";
import { LIMITS } from "./limits";

/** What `_creationTime` adds to a document: `"_creationTime"`, its terminator and a float. */
const CREATION_BYTES = 14 + 9;

const UNITS = ["B", "KiB", "MiB", "GiB"] as const;

const encoder = new TextEncoder();
const ASCII = /^[\t\n\r -~]*$/;

/**
 * A document's size as Convex measures it (convex-backend `crates/value/src/size.rs`, convex-js
 * `getConvexSize`), added one node at a time as a walk visits them.
 */
export class DocumentSize {
  bytes = 0;
  /** Where {@link utf8} encodes text to count it, grown to the longest text it has counted. */
  #scratch = new Uint8Array(0);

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
        this.bytes += 2 + this.utf8(value);
        return;
    }
    if (value === null) this.bytes += 1;
    else if (value instanceof ArrayBuffer) this.bytes += 2 + value.byteLength;
    else if (value === commitTsPlaceholder) this.bytes += 9;
    else this.bytes += 2;
  }

  key(key: string): void {
    this.bytes += this.utf8(key) + 1;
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
   * else an `_id` of a hosted id `id` characters long and a `_creationTime`. `own` is the row's
   * own size where a walk already measured it.
   */
  static measure(
    row: Record<string, unknown>,
    id: number,
    own: number = DocumentSize.value(row),
  ): number {
    let bytes = own;
    if (row._id === undefined) bytes += DocumentSize.id(id);
    if (row._creationTime === undefined) bytes += CREATION_BYTES;
    return bytes;
  }

  /**
   * `value`'s size as Convex measures it (convex-js `getConvexSize`), an object's `undefined`
   * fields left out. Walked without recursion.
   */
  static value(value: unknown): number {
    const size = new DocumentSize();
    const stack: unknown[] = [value];
    while (stack.length > 0) {
      const next = stack.pop();
      size.node(next);
      if (Array.isArray(next)) stack.push(...next);
      else if (
        typeof next === "object" &&
        next !== null &&
        !(next instanceof ArrayBuffer) &&
        next !== commitTsPlaceholder
      ) {
        for (const key of Object.keys(next)) {
          const entry: unknown = Reflect.get(next, key);
          if (entry === undefined) continue;
          size.key(key);
          stack.push(entry);
        }
      }
    }
    return size.bytes;
  }

  /** Convex's refusal of a stored document `bytes` long, or `undefined` when it fits. */
  static refusal(bytes: number): string | undefined {
    if (bytes <= LIMITS.documentBytes) return undefined;
    return `Value is too large (${DocumentSize.format(bytes)} > maximum size ${DocumentSize.format(LIMITS.documentBytes)})`;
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

  /**
   * The UTF-8 length of well-formed text, as the encoder writes it: printable ASCII text's is its
   * unit count, which a native regular expression finds at a fraction of the encoder's cost on
   * Convex's runtime; a loop over its code units runs interpreted on Hermes, at about a hundred
   * times the encoder's cost on long text.
   */
  utf8(text: string): number {
    if (ASCII.test(text)) return text.length;
    if (this.#scratch.length < 3 * text.length) this.#scratch = new Uint8Array(3 * text.length);
    return encoder.encodeInto(text, this.#scratch).written;
  }
}
