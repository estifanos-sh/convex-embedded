import { EmbeddedInvalidArgumentError } from "../lib/error";
import { commitTsPlaceholder } from "../lib/commit";
import { record } from "../lib/record";
import {
  CommitTsPlaceholder,
  convexToJson,
  jsonToConvex,
  type JSONValue,
  type Value as ConvexValue,
} from "convex/values";
import { pendingColumn } from "../storage/types";
import { DocumentSize } from "../lib/size";
import { LIMITS } from "../lib/limits";
import { Stored } from "../lib/stored";
import { Writer } from "../lib/writer";

// convex-backend `crates/convex/sync_types/src/identifier.rs`, `crates/value/src/{array,object,size}.rs`
// and `crates/common/src/document.rs`; convex-js `src/values/value.ts`.
const MIN_INT64 = -(1n << 63n);
const MAX_INT64 = (1n << 63n) - 1n;
const MAX_VALUE_FOR_ERROR_LENGTH = 16384;
/** A high surrogate no low one follows, or a low one no high one precedes, as code units. */
const LONE_SURROGATE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;

/**
 * What a checking walk answers: a copy of every array and object (`copy`), a copy frozen as it is
 * built (`freeze`), or the value itself, copied only where an object must leave an absent field
 * out (`share`), for a value that is copied on its way anyway.
 */
export type Copying = "copy" | "freeze" | "share";

export interface Frozen {
  bytes: number;
  shareable: boolean;
}

/** Convex values as the runtime holds them: checked, copied, compared, frozen, and carried as text. */
export class Value {
  /**
   * Whether `text` pairs every surrogate, checked by the code units themselves on every host:
   * Hermes has no `String.prototype.isWellFormed`, and the device refuses what the deployment does.
   */
  static wellFormed(text: string): boolean {
    return !LONE_SURROGATE.test(text);
  }

  static readonly view = Symbol("value.view");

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
  static check(
    value: unknown,
    settled?: string,
    level = 0,
    copying: Copying = "copy",
  ): ConvexValue {
    if (value === undefined) return null;
    const walk: Walk = new Walk(undefined, copying);
    const copied = walk.visit(value, "value", level, true);
    walk.visited(copied);
    if (settled !== undefined && walk.pending) Value.unsettled(settled);
    if (copied === value) return copied;
    if (walk.aliasable) Value.freeze(copied);
    return copied;
  }

  /**
   * A write's document, checked as Convex checks a value and encoded once, as the run that stages
   * it reads it (\`Writer.document\`): nothing is copied, and a value a page answered is carried as
   * the page's records (\`Stored\`). A collaborative field's value (\`merged\`) is held to the
   * field bounds its write law measures (\`fits\`), not to a document's count of array items and
   * object fields. The store holds the row to a document's bounds and its table's validator.
   */
  static write(fields: Record<string, unknown>, merged: ReadonlySet<string>): Uint8Array {
    const walk: Walk = new Walk(undefined, "share", merged);
    walk.visit(fields, "value", 0, false);
    for (const key of Object.keys(fields)) {
      if (fields[key] !== undefined && key.startsWith("_")) {
        throw new EmbeddedInvalidArgumentError(
          `Field '${key}' starts with an underscore, which is only allowed for system fields like '_id'`,
        );
      }
    }
    return Writer.encode((out) => out.document(fields, merged), 64);
  }

  /**
   * A stored document's size but its `_id`, and its nesting, as Convex measures them, for one
   * whose values are already Convex values.
   */
  static measure(fields: Record<string, unknown>): {
    readonly bytes: number;
    readonly nesting: number;
  } {
    const size = new DocumentSize();
    const walk: Walk = new Walk(size);
    walk.visit(fields, "value", 0, false);
    return { bytes: size.document, nesting: walk.nesting };
  }

  /** Convex's refusal of a document nested `nesting` levels deep, or `undefined` when within. */
  static nested(nesting: number): string | undefined {
    return nesting > LIMITS.documentNesting
      ? `Document is too nested (nested ${nesting} levels deep > maximum nesting ${LIMITS.documentNesting})`
      : undefined;
  }

  /**
   * `value` checked as a Convex object; `level` is the nesting it stands at, 1 for a function's
   * arguments, which travel inside one array; `copying` says what it answers of it.
   */
  static object(
    value: unknown,
    level = 0,
    copying: Copying = "copy",
  ): Record<string, ConvexValue | undefined> {
    const checked = Value.check(value, undefined, level, copying);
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
    if (Array.isArray(value)) return value.map((entry: unknown) => Value.clone(entry));
    const fields = Value.plain(value);
    if (fields === undefined) return value;
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(fields)) {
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
      `${surface} cannot contain db.vars.commitTs: Convex takes it only in a mutation's writes, ` +
        "its index ranges, and the arguments of the functions it calls.",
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

  /**
   * Whether `a` and `b` are one value, walking both only as far as their first difference and
   * copying neither. A pending commit timestamp equals only another, as convex-backend's
   * `PendingValue` does, though {@link compare} orders it as the largest integer.
   */
  static equal(a: unknown, b: unknown): boolean {
    if (a === b) return a !== 0 || Object.is(a, b);
    if (typeof a !== "object" || typeof b !== "object" || a === null || b === null)
      return typeof a === "number" && Number.isNaN(a) && Value.compare(a, b) === 0;
    if (pending(a) || pending(b)) return pending(a) && pending(b);
    if (a instanceof ArrayBuffer || b instanceof ArrayBuffer) {
      if (!(a instanceof ArrayBuffer && b instanceof ArrayBuffer)) return false;
      if (a.byteLength !== b.byteLength) return false;
      const left = new Uint8Array(a);
      const right = new Uint8Array(b);
      for (let at = 0; at < left.length; at += 1) if (left[at] !== right[at]) return false;
      return true;
    }
    if (Array.isArray(a) || Array.isArray(b)) {
      if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;
      for (let at = 0; at < a.length; at += 1) if (!Value.equal(a[at], b[at])) return false;
      return true;
    }
    const left = record(a);
    const right = record(b);
    if (left === undefined || right === undefined) return false;
    let keys = 0;
    for (const key in left) {
      if (!Object.hasOwn(left, key)) continue;
      keys += 1;
      if (!Object.hasOwn(right, key) || !Value.equal(left[key], right[key])) return false;
    }
    for (const key in right) if (Object.hasOwn(right, key)) keys -= 1;
    return keys === 0;
  }

  /**
   * The order an index sorts values in, convex-backend's (`crates/value/src/sorting.rs`, `Ord for
   * ConvexValue`, which it holds equal to its sort keys), and so the store's keys and `.filter`'s:
   * a missing value, null, integers, floats in IEEE total order, booleans, strings by their UTF-8
   * bytes, bytes, arrays and objects element by element, a prefix first. A pending commit
   * timestamp is the largest integer, as the backend's pre-commit view holds it
   * (`crates/value/src/pending.rs`, `MAX_COMMIT_TS`), and every NaN the one a stored value holds.
   */
  static compare(a: unknown, b: unknown): number {
    const ranks = rank(a) - rank(b);
    if (ranks !== 0) return ranks < 0 ? -1 : 1;
    if (typeof a === "number" && typeof b === "number") return float(a, b);
    if (typeof a === "string" && typeof b === "string") return text(a, b);
    if (typeof a === "boolean" && typeof b === "boolean") return Number(a) - Number(b);
    if (a instanceof ArrayBuffer && b instanceof ArrayBuffer) {
      const left = new Uint8Array(a);
      const right = new Uint8Array(b);
      const length = Math.min(left.length, right.length);
      for (let at = 0; at < length; at += 1) {
        const order = (left[at] ?? 0) - (right[at] ?? 0);
        if (order !== 0) return order < 0 ? -1 : 1;
      }
      return Math.sign(left.length - right.length);
    }
    if (Array.isArray(a) && Array.isArray(b)) {
      const length = Math.min(a.length, b.length);
      for (let at = 0; at < length; at += 1) {
        const order = Value.compare(a[at], b[at]);
        if (order !== 0) return order;
      }
      return Math.sign(a.length - b.length);
    }
    if (rank(a) === 2) {
      const left = typeof a === "bigint" ? a : MAX_INT64;
      const right = typeof b === "bigint" ? b : MAX_INT64;
      return left < right ? -1 : left > right ? 1 : 0;
    }
    const left = entries(a);
    const right = entries(b);
    if (left === undefined || right === undefined) return 0;
    const length = Math.min(left.length, right.length);
    for (let at = 0; at < length; at += 1) {
      const [leftKey, leftValue] = left[at] ?? ["", null];
      const [rightKey, rightValue] = right[at] ?? ["", null];
      const order = text(leftKey, rightKey) || Value.compare(leftValue, rightValue);
      if (order !== 0) return order;
    }
    return Math.sign(left.length - right.length);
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

/** One traversal of a tree: what it found decides whether the tree can be shared as it is. */
class Walk {
  aliasable = true;
  binary = false;
  pending = false;
  views = false;
  deepest = 0;
  /** The nesting of what {@link visit} walked, as Convex counts it: one for each array or object. */
  nesting = 0;
  /**
   * The keys and indexes from the walk's root to the value it visits, which name its path only
   * when a check refuses it: building the path of every value it passes costs more than the check.
   */
  readonly #trail: (string | number)[] = [];
  #root = "";

  /** How many collaborative values the walk stands inside, whose counts `fits` bounds instead. */
  #fitted = 0;

  /**
   * Measures every node the walk visits with `size`, when given. `copying` says what a copying
   * visit answers; see {@link Copying}.
   */

  constructor(
    private readonly size?: DocumentSize,
    private readonly copying: Copying = "copy",
    private readonly merged?: ReadonlySet<string>,
  ) {}

  /** The path of the value the walk visits, as Convex's refusals print it. */
  #path(): string {
    let path = this.#root;
    for (const step of this.#trail) path += typeof step === "number" ? `[${step}]` : `.${step}`;
    return path;
  }

  /** Convex's refusal of an object holding `count` fields. */
  static crowded(count: number): never {
    throw new EmbeddedInvalidArgumentError(
      `Object has too many fields (${count} > maximum number ${LIMITS.objectFields})`,
    );
  }

  /** Convex's refusal of a value nested past `valueNesting`, which it meets building the 65th level. */
  private static nested(path: string): never {
    throw new EmbeddedInvalidArgumentError(
      `${path}: Value is too nested (nested ${LIMITS.valueNesting + 1} levels deep > maximum nesting ${LIMITS.valueNesting})`,
    );
  }

  /** Convex's refusal of an object that is not a plain one, as `convexToJson` words it. */
  private static unsupported(value: unknown, path: string): never {
    const prototype: { constructor?: { name?: string } } | null = Object.getPrototypeOf(value);
    const type = prototype?.constructor?.name;
    const name =
      value instanceof Set ? "Set" : value instanceof Map ? "Map" : type ? `${type} ` : "";
    const shown = value instanceof Set || value instanceof Map ? [...value] : value;
    throw new EmbeddedInvalidArgumentError(
      `${name}${Walk.shown(shown)} is not a supported Convex type (present at path ${path}). To learn about Convex's supported types, see https://docs.convex.dev/using/types.`,
    );
  }

  /** convex-js `stringifyValueForError`. */
  private static shown(value: unknown): string {
    const text =
      JSON.stringify(value, (_key, entry: unknown) =>
        entry === undefined
          ? "undefined"
          : typeof entry === "function"
            ? "[Function]"
            : typeof entry === "symbol"
              ? String(entry)
              : typeof entry === "bigint"
                ? `${entry.toString()}n`
                : entry,
      ) ?? String(value);
    if (text.length <= MAX_VALUE_FOR_ERROR_LENGTH) return text;
    const rest = "[...truncated]";
    let end = MAX_VALUE_FOR_ERROR_LENGTH - rest.length;
    if ((text.codePointAt(end - 1) ?? 0) > 0xffff) end -= 1;
    return text.slice(0, end) + rest;
  }

  verify(value: unknown, path: string, depth: number): asserts value is ConvexValue {
    this.visit(value, path, depth, false);
  }

  /**
   * Checks the tree at `path` and, when `copy` is set, returns what a caller may hold; see
   * {@link #visit}.
   */
  visit(value: unknown, path: string, depth: number, copy: boolean): unknown {
    this.#root = path;
    this.#trail.length = 0;
    return this.#visit(value, depth, copy);
  }

  /**
   * Checks the tree and, when `copy` is set, returns what a caller may hold: every subtree frozen
   * throughout and free of binary and views as it is, since no one can change it, and a copy of
   * the rest. Sharing is what keeps a result of stored rows from costing a copy of every row.
   */
  #visit(value: unknown, depth: number, copy: boolean): unknown {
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
            `${this.#path()}: string is not valid Unicode (contains an unpaired surrogate).`,
          );
        }
        return value;
      case "boolean":
      case "number":
        return value;
      case "bigint":
        if (value < MIN_INT64 || value > MAX_INT64) {
          throw new EmbeddedInvalidArgumentError(
            `${this.#path()}: BigInt ${value} does not fit into a 64-bit signed integer.`,
          );
        }
        return value;
      case "object":
        break;
      case "function":
      case "symbol":
        Walk.unsupported(value, this.#path());
      default:
        throw new EmbeddedInvalidArgumentError(
          `${this.#path()} is not a valid Convex value: unexpected ${typeof value}`,
        );
    }
    if (value instanceof ArrayBuffer) {
      this.aliasable = false;
      return copy ? Value.clone(value) : value;
    }
    if (depth >= LIMITS.valueNesting) Walk.nested(this.#path());
    this.nesting = Math.max(this.nesting, depth + 1);
    const view = Reflect.get(value, Value.view) === true;
    if (view) this.views = true;
    // An observed view reads through to the document it wraps, marker and all, but is not it.
    const stored = view ? undefined : Stored.read(value);
    if (stored !== undefined) {
      if (depth + 1 + stored.depth > LIMITS.valueNesting) Walk.nested(this.#path());
      this.nesting = Math.max(this.nesting, depth + 1 + stored.depth);
      // `node` counted the container's own two bytes, which its mark's size holds too.
      if (this.size !== undefined) this.size.bytes += stored.size - 2;
      return value;
    }
    const frozen = Object.isFrozen(value);
    if (!frozen) this.aliasable = false;
    const shared = (frozen || this.copying === "share") && !view;
    if (Array.isArray(value)) {
      if (this.#fitted === 0 && value.length > LIMITS.arrayItems) {
        throw new EmbeddedInvalidArgumentError(
          `${this.#path()}: Array length is too long (${value.length} > maximum length ${LIMITS.arrayItems})`,
        );
      }
      let out: unknown[] | undefined =
        copy && !shared ? Array.from({ length: value.length }) : undefined;
      for (let index = 0; index < value.length; index += 1) {
        const entry: unknown = value[index];
        if (entry === undefined)
          throw new EmbeddedInvalidArgumentError(
            `undefined array element at ${this.#path()}[${index}]`,
          );
        // A stored item is shared as it is, measured by its mark, as `#visit` shares it, without
        // the call: a list a handler read and wrote back holds thousands. A view, whose read
        // traps forward its document's fields, holds no mark of its own.
        const stored = typeof entry === "object" && entry !== null ? Stored.read(entry) : undefined;
        if (stored !== undefined) {
          if (depth + 2 + stored.depth > LIMITS.valueNesting) {
            this.#trail.push(index);
            Walk.nested(this.#path());
          }
          if (depth + 2 + stored.depth > this.nesting) this.nesting = depth + 2 + stored.depth;
          if (this.size !== undefined) this.size.bytes += stored.size;
          if (out !== undefined) out[index] = entry;
          continue;
        }
        this.#trail.push(index);
        const next = this.#visit(entry, depth + 1, copy);
        this.#trail.pop();
        if (out === undefined && next !== entry) out = value.slice(0, index);
        if (out !== undefined) out[index] = next;
      }
      if (out !== undefined && this.copying === "freeze") Object.freeze(out);
      return out ?? value;
    }
    const fields = Value.plain(value);
    if (!fields) Walk.unsupported(value, this.#path());
    const keys = Object.keys(fields);
    if (this.#fitted === 0 && keys.length > LIMITS.objectFields) {
      const count = keys.filter((key) => fields[key] !== undefined).length;
      if (count > LIMITS.objectFields) Walk.crowded(count);
    }
    let out: Record<string, unknown> | undefined = copy && !shared ? {} : undefined;
    for (let index = 0; index < keys.length; index += 1) {
      const key = keys[index] as string;
      const entry = fields[key];
      if (entry === undefined) {
        // Convex holds no absent field: an object shared as it is leaves one out by copying.
        if (copy) out ??= this.prefix(fields, keys, index);
        continue;
      }
      const refusal = fieldRefusal(key);
      if (refusal !== undefined)
        throw new EmbeddedInvalidArgumentError(`${this.#path()}: ${refusal}`);
      this.size?.key(key);
      const fitted = this.#trail.length === 0 && this.merged?.has(key) === true;
      if (fitted) this.#fitted += 1;
      this.#trail.push(key);
      const next = this.#visit(entry, depth + 1, copy && !fitted);
      this.#trail.pop();
      if (fitted) this.#fitted -= 1;
      if (out === undefined && next !== entry) out = this.prefix(fields, keys, index);
      if (out !== undefined) Value.put(out, key, next);
    }
    if (out !== undefined && this.copying === "freeze") Object.freeze(out);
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
    if (value instanceof ArrayBuffer) {
      this.binary = true;
      return 24 + value.byteLength;
    }
    const stored = Stored.read(value);
    if (stored !== undefined) {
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

function pending(value: unknown): boolean {
  return value === commitTsPlaceholder || pendingColumn(value) !== undefined;
}

/** A value's place among Convex's types, as convex-backend's `type_tag` numbers them. */
function rank(value: unknown): number {
  switch (typeof value) {
    case "undefined":
      return 0;
    case "bigint":
      return 2;
    case "number":
      return 3;
    case "boolean":
      return 4;
    case "string":
      return 5;
  }
  if (value === null) return 1;
  if (pending(value)) return 2;
  if (value instanceof ArrayBuffer) return 6;
  if (Array.isArray(value)) return 7;
  return 10;
}

/** IEEE total order, -0 below 0, with every NaN the positive one the codec writes. */
function float(a: number, b: number): number {
  if (a < b) return -1;
  if (a > b) return 1;
  if (a === b) return Object.is(a, b) ? 0 : Object.is(a, -0) ? -1 : 1;
  return Number.isNaN(a) ? (Number.isNaN(b) ? 0 : 1) : -1;
}

/**
 * Two strings in UTF-8 byte order, which is code point order. Code units order as code points
 * except where a surrogate meets U+E000..U+FFFF, so `utf8` lifts surrogates above that range.
 */
function text(a: string, b: string): number {
  const length = Math.min(a.length, b.length);
  for (let at = 0; at < length; at += 1) {
    const left = a.charCodeAt(at);
    const right = b.charCodeAt(at);
    if (left !== right) return utf8(left) < utf8(right) ? -1 : 1;
  }
  return Math.sign(a.length - b.length);
}

function utf8(unit: number): number {
  return unit < 0xd800 ? unit : unit < 0xe000 ? unit + 0x2000 : unit - 0x800;
}

/** An object's fields but absent ones, in the order of their names. */
function entries(value: unknown): [string, unknown][] | undefined {
  const fields = record(value);
  if (fields === undefined) return undefined;
  const out: [string, unknown][] = [];
  for (const key of Object.keys(fields)) {
    const entry = fields[key];
    if (entry !== undefined) out.push([key, entry]);
  }
  return out.sort(([left], [right]) => text(left, right));
}

/**
 * convex-js `validateObjectField`: the rules every object key holds, a document's own included;
 * what `key` breaks, or `undefined`.
 */
function fieldRefusal(key: string): string | undefined {
  if (key.length > LIMITS.fieldNameLength)
    return `Field name ${key} exceeds maximum field name length ${LIMITS.fieldNameLength}.`;
  if (key.startsWith("$")) return `Field name ${key} starts with a '$', which is reserved.`;
  for (let i = 0; i < key.length; i += 1) {
    const charCode = key.charCodeAt(i);
    if (charCode < 32 || charCode >= 127)
      return `Field name ${key} has invalid character '${key[i]}': Field names can only contain non-control ASCII characters`;
  }
  return undefined;
}
