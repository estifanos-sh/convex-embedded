import { EmbeddedInvalidArgumentError } from "../lib/error";
import { commitTsPlaceholder } from "../lib/commit";
import { record } from "../lib/record";
import {
  CommitTsPlaceholder,
  compareValues,
  convexToJson,
  jsonToConvex,
  type JSONValue,
  type Value as ConvexValue,
} from "convex/values";
import { pendingColumn } from "../storage/types";
import { Size } from "../merge/limits";

const MAX_FIELD_NAME_LENGTH = 1024;
const MIN_INT64 = -(1n << 63n);
const MAX_INT64 = (1n << 63n) - 1n;
const MAX_ARRAY_LENGTH = 8192;
const MAX_OBJECT_FIELDS = 1024;
const MAX_NESTING_DEPTH = 16;

/**
 * A document's data as a write stages it: checked and copied, whether it holds a pending commit
 * timestamp, and whether it fits a document's bounds.
 */
export interface RowData {
  readonly value: Record<string, unknown>;
  readonly pending: boolean;
  readonly fits: boolean;
}

export interface Frozen {
  bytes: number;
  shareable: boolean;
}

/** What a stored document's marker records: its deepest object's level below it, and its size. */
export class StoredMark {
  constructor(
    readonly depth: number,
    readonly bytes: number,
  ) {}
}

/** Convex values as the runtime holds them: checked, copied, compared, frozen, and carried as text. */
export class Value {
  /**
   * Whether `text` pairs every surrogate, checked by the code units themselves on every host:
   * Hermes has no `String.prototype.isWellFormed`, and the device refuses what the deployment does.
   */
  static wellFormed(text: string): boolean {
    for (let at = 0; at < text.length; at += 1) {
      const unit = text.charCodeAt(at);
      if (unit >= 0xdc00 && unit <= 0xdfff) return false;
      if (unit < 0xd800 || unit > 0xdbff) continue;
      const next = text.charCodeAt(at + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) return false;
      at += 1;
    }
    return true;
  }

  static readonly view = Symbol("value.view");
  /**
   * Marks a frozen, binary-free document the store's row decoder built from bytes the artifact
   * checked when it stored them; its value is a {@link StoredMark}. A check shares such a
   * document without walking it again, bounding only its depth, and a freeze answers its size.
   */
  static readonly stored = Symbol("value.stored");

  static encode(value: unknown): string {
    return JSON.stringify(Value.json(value));
  }

  static decode(text: string): ConvexValue {
    return Value.convex(Value.parse(text));
  }

  /** Parsed JSON text: without a reviver, `JSON.parse` yields nothing outside `JSONValue`. */
  static parse(text: string): JSONValue {
    const parsed: JSONValue = JSON.parse(text);
    return parsed;
  }

  /** The value's Convex JSON; the walk that produces it is the check. */
  static json(value: unknown): JSONValue {
    if (value === undefined) return null;
    const walk: Walk = new Walk();
    walk.verify(value, "value", 0);
    return Value.convexJson(value);
  }

  /**
   * Convex JSON as a value. Convex's own decoder assigns each object key, so a `__proto__` key
   * would replace the object's prototype instead of arriving as data; objects are rebuilt here
   * with every key an own property, and only tagged leaves go through Convex.
   */
  static convex(json: JSONValue): ConvexValue {
    if (Array.isArray(json)) return json.map((entry) => Value.convex(entry));
    if (json === null || typeof json !== "object") return jsonToConvex(json);
    const keys = Object.keys(json);
    if (keys.length === 1 && keys[0]?.startsWith("$")) return jsonToConvex(json);
    const out: Record<string, ConvexValue> = {};
    for (const key of keys) {
      if (key.startsWith("$"))
        throw new EmbeddedInvalidArgumentError(
          `Field name ${key} starts with a '$', which is reserved.`,
        );
      const entry = json[key];
      if (entry !== undefined) Value.put(out, key, Value.convex(entry));
    }
    return out;
  }

  /** A value's Convex JSON, every object key an own property of the result; see {@link convex}. */
  static convexJson(value: unknown): JSONValue {
    if (Array.isArray(value)) return value.map((entry: unknown) => Value.convexJson(entry));
    const fields = Value.plain(value);
    if (fields === undefined || value === null) return convexToJson(value as ConvexValue);
    const out: Record<string, JSONValue> = {};
    const keys = Object.keys(fields).sort((left, right) =>
      left < right ? -1 : left > right ? 1 : 0,
    );
    for (const key of keys) {
      const entry = fields[key];
      if (entry !== undefined) Value.put(out, key, Value.convexJson(entry));
    }
    return out;
  }

  /** Whether `value` is a Convex value; the first thing that is not one is named in the throw. */
  static verify(value: unknown, path: string): void {
    const walk: Walk = new Walk();
    walk.verify(value, path, 0);
  }

  /**
   * A frozen binary-free tree can be shared unless it contains an observed view: its proxy must
   * stay inside the handler, while the returned snapshot must still pass through its read traps.
   */
  static check(value: unknown, settled?: string): ConvexValue {
    if (value === undefined) return null;
    const walk: Walk = new Walk();
    const copied = walk.visit(value, "value", 0, true);
    walk.visited(copied);
    if (settled !== undefined && walk.pending) Value.unsettled(settled);
    if (copied === value) return copied;
    if (walk.aliasable) Value.freeze(copied);
    return copied;
  }

  /** A write's document data, checked, copied and measured in one walk; see {@link RowData}. */
  static data(fields: Record<string, unknown>): RowData {
    const size = new Size();
    const walk: Walk = new Walk(size);
    const value = Value.plain(walk.visit(fields, "value", 0, true));
    if (value === undefined) throw new EmbeddedInvalidArgumentError("expected a Convex object");
    return { value, pending: walk.pending, fits: size.fits };
  }

  static object(value: unknown): Record<string, ConvexValue | undefined> {
    const checked = Value.check(value);
    if (
      typeof checked !== "object" ||
      checked === null ||
      checked instanceof CommitTsPlaceholder ||
      Array.isArray(checked) ||
      checked instanceof ArrayBuffer
    ) {
      throw new EmbeddedInvalidArgumentError("expected a Convex object");
    }
    return checked;
  }

  /**
   * Stores `entry` under `key` as an own data property. A key read from a document is data, so an
   * assignment must never reach the `__proto__` accessor and replace the object's prototype.
   */
  static put(target: Record<string, unknown>, key: string, entry: unknown): void {
    if (key !== "__proto__") {
      target[key] = entry;
      return;
    }
    Object.defineProperty(target, key, {
      value: entry,
      writable: true,
      enumerable: true,
      configurable: true,
    });
  }

  static clone<T>(value: T): T;
  static clone(value: unknown): unknown {
    if (value === null || typeof value !== "object") return value;
    if (value === commitTsPlaceholder) return value;
    if (value instanceof ArrayBuffer) return value.slice(0);
    if (ArrayBuffer.isView(value)) {
      return new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice().buffer;
    }
    if (Array.isArray(value)) return value.map((entry: unknown) => Value.clone(entry));
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(value)) {
      if (entry !== undefined) Value.put(out, key, Value.clone(entry));
    }
    return out;
  }

  /**
   * Freezes every object in the tree; the estimate is what caching it costs, and `depth` how many
   * levels of objects it holds, itself among them.
   */
  static freeze(value: unknown): Frozen & { readonly depth: number } {
    const walk = new Walk();
    return { bytes: walk.freeze(value, 0), shareable: !walk.binary, depth: walk.deepest };
  }

  /** Whether the tree holds a pending commit timestamp anywhere. */
  static pending(value: unknown): boolean {
    if (value === commitTsPlaceholder) return true;
    if (value === null || typeof value !== "object") return false;
    if (Array.isArray(value)) return value.some((entry) => Value.pending(entry));
    return Object.values(value).some((entry) => Value.pending(entry));
  }

  static settled(value: unknown, surface: string): void {
    if (Value.pending(value)) Value.unsettled(surface);
  }

  private static unsettled(surface: string): never {
    throw new EmbeddedInvalidArgumentError(
      `${surface} cannot contain db.vars.commitTs outside a mutation write.`,
    );
  }

  /** The tree with every pending commit timestamp replaced by the one the commit assigned. */
  static resolve<T extends Record<string, unknown>>(value: T, timestamp: bigint): T;
  static resolve(value: unknown, timestamp: bigint): unknown;
  static resolve(value: unknown, timestamp: bigint): unknown {
    if (value === commitTsPlaceholder) return timestamp;
    if (Array.isArray(value)) return value.map((entry) => Value.resolve(entry, timestamp));
    const fields = Value.plain(value);
    if (fields === undefined) return value;
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(fields)) {
      Value.put(out, key, Value.resolve(entry, timestamp));
    }
    return out;
  }

  /** Replaces Convex's tagged JSON encodings inside a stored document with their values, in place. */
  static revive(doc: Record<string, unknown>): void {
    for (const key of Object.keys(doc)) {
      const entry = doc[key];
      const next = revived(entry);
      if (next !== entry) Value.put(doc, key, next);
    }
  }

  static equal(a: unknown, b: unknown): boolean {
    return Value.compare(a, b) === 0;
  }

  /** Convex's ordering, with a pending commit timestamp placed at the top of the int64 range. */
  static compare(a: unknown, b: unknown): number {
    const held = (value: unknown) => value as ConvexValue | undefined;
    const aPending = a === commitTsPlaceholder || pendingColumn(a) !== undefined;
    const bPending = b === commitTsPlaceholder || pendingColumn(b) !== undefined;
    if (aPending) {
      if (bPending) return 0;
      if (b === MAX_INT64) return -1;
      return compareValues(MAX_INT64, held(b));
    }
    if (bPending) {
      if (a === MAX_INT64) return 1;
      return compareValues(held(a), MAX_INT64);
    }
    return compareValues(held(a), held(b));
  }

  /** The value as a plain object, or `undefined` for anything with another prototype. */
  static plain(value: unknown): Record<string, unknown> | undefined {
    const fields = record(value);
    if (fields === undefined) return undefined;
    const prototype: { constructor?: { name?: string } } | null = Object.getPrototypeOf(fields);
    return prototype === null ||
      prototype === Object.prototype ||
      prototype.constructor?.name === "Object"
      ? fields
      : undefined;
  }
}

function revived(value: unknown): unknown {
  if (Array.isArray(value)) {
    for (let i = 0; i < value.length; i += 1) value[i] = revived(value[i]);
    return value;
  }
  const fields = Value.plain(value);
  if (fields === undefined) return value;
  const keys = Object.keys(fields);
  const [tag = ""] = keys;
  const tagged = fields[tag];
  // Convex's tagged encodings carry a string (`$integer`, `$float`, `$bytes`) or `null`.
  if (keys.length === 1 && tag.startsWith("$") && (typeof tagged === "string" || tagged === null)) {
    return jsonToConvex({ [tag]: tagged });
  }
  for (const key of keys) {
    const entry = fields[key];
    const next = revived(entry);
    if (next !== entry) Value.put(fields, key, next);
  }
  return fields;
}

/** One traversal of a tree: what it found decides whether the tree can be shared as it is. */
class Walk {
  aliasable = true;
  binary = false;
  pending = false;
  views = false;
  deepest = 0;

  /** Measures every node the walk visits, when given; a stored document is then walked too. */
  constructor(private readonly size?: Size) {}

  verify(value: unknown, path: string, depth: number): asserts value is ConvexValue {
    this.visit(value, path, depth, false);
  }

  /**
   * Checks the tree and, when `copy` is set, returns what a caller may hold: every subtree frozen
   * throughout and free of binary and views as it is, since no one can change it, and a copy of
   * the rest. Sharing is what keeps a result of stored rows from costing a copy of every row.
   */
  visit(value: unknown, path: string, depth: number, copy: boolean): unknown {
    this.size?.node(value);
    if (value === null) return value;
    if (value === commitTsPlaceholder) {
      this.pending = true;
      return value;
    }
    switch (typeof value) {
      case "string":
        if (!Value.wellFormed(value)) {
          throw new EmbeddedInvalidArgumentError(
            `${path}: string is not valid Unicode (contains an unpaired surrogate).`,
          );
        }
        return value;
      case "boolean":
      case "number":
        return value;
      case "bigint":
        if (value < MIN_INT64 || value > MAX_INT64) {
          throw new EmbeddedInvalidArgumentError(
            `${path}: BigInt ${value} does not fit into a 64-bit signed integer.`,
          );
        }
        return value;
      case "object":
        break;
      default:
        throw new EmbeddedInvalidArgumentError(
          `${path} is not a valid Convex value: unexpected ${typeof value}`,
        );
    }
    if (depth > MAX_NESTING_DEPTH) {
      throw new EmbeddedInvalidArgumentError(
        `${path}: value nests deeper than the maximum ${MAX_NESTING_DEPTH} levels.`,
      );
    }
    if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) {
      this.aliasable = false;
      return copy ? Value.clone(value) : value;
    }
    const view = Reflect.get(value, Value.view) === true;
    if (view) this.views = true;
    // An observed view reads through to the document it wraps, marker and all, but is not it.
    const stored: unknown = view ? undefined : Reflect.get(value, Value.stored);
    if (stored instanceof StoredMark && this.size === undefined) {
      if (depth + stored.depth > MAX_NESTING_DEPTH) {
        throw new EmbeddedInvalidArgumentError(
          `${path}: value nests deeper than the maximum ${MAX_NESTING_DEPTH} levels.`,
        );
      }
      return value;
    }
    const frozen = Object.isFrozen(value);
    if (!frozen) this.aliasable = false;
    const shared = frozen && !view;
    if (Array.isArray(value)) {
      if (value.length > MAX_ARRAY_LENGTH) {
        throw new EmbeddedInvalidArgumentError(
          `${path}: array has ${value.length} values, exceeding the maximum ${MAX_ARRAY_LENGTH}.`,
        );
      }
      let out: unknown[] | undefined =
        copy && !shared ? Array.from({ length: value.length }) : undefined;
      for (let index = 0; index < value.length; index += 1) {
        const entry: unknown = value[index];
        if (entry === undefined)
          throw new EmbeddedInvalidArgumentError(`undefined array element at ${path}[${index}]`);
        const next = this.visit(entry, `${path}[${index}]`, depth + 1, copy);
        if (out === undefined && next !== entry) out = value.slice(0, index);
        if (out !== undefined) out[index] = next;
      }
      return out ?? value;
    }
    const fields = Value.plain(value);
    if (!fields) throw new EmbeddedInvalidArgumentError(`${path} must be a plain Convex object`);
    const keys = Object.keys(fields);
    let out: Record<string, unknown> | undefined = copy && !shared ? {} : undefined;
    let count = 0;
    for (let index = 0; index < keys.length; index += 1) {
      const key = keys[index] as string;
      const entry = fields[key];
      if (entry === undefined) continue;
      fieldName(key, path);
      this.size?.key(key);
      if ((count += 1) > MAX_OBJECT_FIELDS) {
        throw new EmbeddedInvalidArgumentError(
          `${path}: object has more than the maximum ${MAX_OBJECT_FIELDS} fields.`,
        );
      }
      const next = this.visit(entry, `${path}.${key}`, depth + 1, copy);
      if (out === undefined && next !== entry) out = this.prefix(fields, keys, index);
      if (out !== undefined) Value.put(out, key, next);
    }
    return out ?? value;
  }

  /** What {@link visit} returned is a Convex value: the walk that built it checked every node. */
  visited(_value: unknown): asserts _value is ConvexValue {}

  /** A fresh object holding the fields before `end`, as a shared object held them. */
  private prefix(
    fields: Record<string, unknown>,
    keys: readonly string[],
    end: number,
  ): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (let index = 0; index < end; index += 1) {
      const key = keys[index] as string;
      const entry = fields[key];
      if (entry !== undefined) Value.put(out, key, entry);
    }
    return out;
  }

  freeze(value: unknown, level: number): number {
    if (value === undefined || value === null) return 16;
    switch (typeof value) {
      case "boolean":
      case "number":
        return 8;
      case "string":
        return 24 + value.length * 2;
      case "object":
        break;
      default:
        return 16;
    }
    if (value === commitTsPlaceholder) return 16;
    if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) {
      this.binary = true;
      return 24 + value.byteLength;
    }
    const stored: unknown = Reflect.get(value, Value.stored);
    if (stored instanceof StoredMark) {
      this.deepest = Math.max(this.deepest, level + 1 + stored.depth);
      return stored.bytes;
    }
    this.deepest = Math.max(this.deepest, level + 1);
    let bytes: number;
    if (Array.isArray(value)) {
      bytes = 32 + value.length * 8;
      for (const entry of value) bytes += this.freeze(entry, level + 1);
    } else {
      bytes = 48;
      for (const [key, entry] of Object.entries(value)) {
        bytes += 24 + key.length * 2 + this.freeze(entry, level + 1);
      }
    }
    Object.freeze(value);
    return bytes;
  }
}

function fieldName(key: string, path: string): void {
  if (key.length === 0) {
    throw new EmbeddedInvalidArgumentError(`${path}: field names must be nonempty.`);
  }
  if (key.length > MAX_FIELD_NAME_LENGTH) {
    throw new EmbeddedInvalidArgumentError(
      `${path}: field name ${key} exceeds maximum field name length ${MAX_FIELD_NAME_LENGTH}.`,
    );
  }
  if (key.startsWith("$")) {
    throw new EmbeddedInvalidArgumentError(
      `${path}: field name ${key} starts with a '$', which is reserved.`,
    );
  }
  for (let i = 0; i < key.length; i += 1) {
    const charCode = key.charCodeAt(i);
    if (charCode < 32 || charCode >= 127) {
      throw new EmbeddedInvalidArgumentError(
        `${path}: field name ${key} has invalid character '${key[i]}': field names can only contain non-control ASCII characters`,
      );
    }
  }
}
