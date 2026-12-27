import { commitTsPlaceholder } from "./commit";
import { LIMITS } from "./limits";
import type {
  Bounds,
  Document,
  Measured,
} from "../../../../docs/spec/runtime/limits/documents.yaml";
import type { Text } from "../../../../docs/spec/runtime/limits/transactions.yaml";

/** {@link Measured} */
const CREATION_BYTES = 14 + 9;

const UNITS = ["B", "KiB", "MiB", "GiB"] as const;

const encoder = new TextEncoder();
const ASCII = /^[\t\n\r -~]*$/;

/** {@link Measured} */
export class DocumentSize {
  bytes = 0;
  /** {@link Measured} */
  #scratch = new Uint8Array(0);

  /** {@link Measured} */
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

  /** {@link Measured} */
  get document(): number {
    return this.bytes + CREATION_BYTES;
  }

  /** {@link Measured} */
  static id(length: number): number {
    return 4 + 2 + length;
  }

  /** {@link Measured} */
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

  /** {@link Measured} */
  static entry(this: void, key: string, value: unknown): number {
    if (value === undefined) return 0;
    const size = new DocumentSize();
    size.key(key);
    return size.bytes + DocumentSize.value(value);
  }

  /** {@link Measured} */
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

  /** {@link Document} {@link Text} */
  static refusal(bytes: number): string | undefined {
    if (bytes <= LIMITS.documentBytes) return undefined;
    return `Value is too large (${DocumentSize.format(bytes)} > maximum size ${DocumentSize.format(LIMITS.documentBytes)})`;
  }

  /** {@link Bounds} */
  static readonly nested = `Value is too nested (nested ${LIMITS.valueNesting + 1} levels deep > maximum nesting ${LIMITS.valueNesting})`;

  /** {@link Bounds} */
  static items(length: number): string | undefined {
    if (length <= LIMITS.arrayItems) return undefined;
    return `Array length is too long (${length} > maximum length ${LIMITS.arrayItems})`;
  }

  /** {@link Bounds} */
  static fields(count: number): string | undefined {
    if (count <= LIMITS.objectFields) return undefined;
    return `Object has too many fields (${count} > maximum number ${LIMITS.objectFields})`;
  }

  /** {@link Text} */
  static format(bytes: number): string {
    let size = bytes;
    let unit = 0;
    while (size >= 1024 && unit < UNITS.length - 1) {
      size /= 1024;
      unit += 1;
    }
    if (Number.isInteger(size)) return `${size} ${UNITS[unit]}`;
    const near = Math.round(size * 100);
    const even = near - size * 100 === 0.5 && near % 2 === 1 ? near - 1 : near;
    return `${(even / 100).toFixed(2)} ${UNITS[unit]}`;
  }

  /** {@link Measured} */
  utf8(text: string): number {
    if (ASCII.test(text)) return text.length;
    if (this.#scratch.length < 3 * text.length) this.#scratch = new Uint8Array(3 * text.length);
    return encoder.encodeInto(text, this.#scratch).written;
  }
}
