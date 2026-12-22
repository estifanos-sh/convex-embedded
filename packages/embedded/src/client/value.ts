import { EmbeddedInadmissibleError, EmbeddedInvalidArgumentError } from "../lib/error";
import { commitTsPlaceholder } from "../lib/commit";
import { compare } from "../lib/compare";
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
import type { Names } from "../../../../docs/spec/runtime/value.yaml";
import type { Checked, Copied, Sorted } from "../../../../docs/spec/runtime/client.yaml";
import type { Fits } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type { Measured } from "../../../../docs/spec/runtime/limits/documents.yaml";

// docs/spec/runtime/client.yaml, Checked
const MIN_INT64 = -(1n << 63n);
const MAX_INT64 = (1n << 63n) - 1n;
const MAX_VALUE_FOR_ERROR_LENGTH = 16384;
/** {@link Checked} */
const LONE_SURROGATE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;

/** {@link Copied} */
export type Copy = "copy" | "freeze";

export interface Frozen {
  bytes: number;
  shareable: boolean;
}

/** {@link Checked} {@link Copied} */
export class Value {
  #aliasable = true;
  #binary = false;
  #pending = false;
  #deepest = 0;
  /** {@link Checked} */
  #nesting = 0;
  /** {@link Checked} */
  readonly #trail: (string | number)[] = [];
  #root = "";
  /** {@link Fits} */
  #fitted = 0;

  private constructor(
    private readonly size?: DocumentSize,
    private readonly copying: Copy = "copy",
    private readonly merged?: ReadonlySet<string>,
  ) {}

  /** {@link Checked} */
  static wellFormed(text: string): boolean {
    return !LONE_SURROGATE.test(text);
  }

  static readonly view = Symbol("value.view");

  /** {@link Checked} */
  static parse(text: string): JSONValue {
    const parsed: JSONValue = JSON.parse(text);
    return parsed;
  }

  /** {@link Checked} */
  static json(value: unknown): JSONValue {
    if (value === undefined) return null;
    const walk: Value = new Value();
    walk.verify(value, "value", 0);
    return Value.convexJson(value);
  }

  /** {@link Checked} */
  static decodeJson(value: unknown): JSONValue {
    if (
      value === null ||
      typeof value === "boolean" ||
      typeof value === "number" ||
      typeof value === "string"
    )
      return value;
    if (Array.isArray(value)) return value.map((entry: unknown) => Value.decodeJson(entry));
    const fields = record(value);
    if (fields === undefined) throw new EmbeddedInvalidArgumentError("expected a JSON value");
    const out: Record<string, JSONValue> = {};
    for (const [key, entry] of Object.entries(fields)) {
      if (entry !== undefined) Value.put(out, key, Value.decodeJson(entry));
    }
    return out;
  }

  /** {@link Checked} */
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
          true,
        );
      const entry = json[key];
      if (entry !== undefined) Value.put(out, key, Value.convex(entry));
    }
    return out;
  }

  /** {@link Checked} */
  static convexJson(value: unknown): JSONValue {
    if (Array.isArray(value)) return value.map((entry: unknown) => Value.convexJson(entry));
    const fields = Value.plain(value);
    if (fields === undefined || value === null) {
      if (
        value === null ||
        typeof value === "bigint" ||
        typeof value === "number" ||
        typeof value === "boolean" ||
        typeof value === "string" ||
        value instanceof ArrayBuffer ||
        value instanceof CommitTsPlaceholder
      )
        return convexToJson(value);
      if (value === commitTsPlaceholder) return { $commitTs: null };
      if (value === undefined)
        throw new EmbeddedInvalidArgumentError(
          "undefined is not a valid Convex value. To learn about Convex's supported types, see https://docs.convex.dev/using/types.",
          true,
        );
      Value.unsupportedRoot(value);
    }
    const out: Record<string, JSONValue> = {};
    const keys = Object.keys(fields).sort(compare);
    for (const key of keys) {
      const entry = fields[key];
      if (entry !== undefined) {
        const refusal = fieldRefusal(key);
        if (refusal !== undefined) throw new EmbeddedInvalidArgumentError(refusal, true);
        Value.put(out, key, Value.convexJson(entry));
      }
    }
    return out;
  }

  /** {@link Checked} */
  static verify(value: unknown, path: string): void {
    const walk: Value = new Value();
    walk.verify(value, path, 0);
  }

  /** {@link Copied} */
  static check(value: unknown, settled?: string, level = 0, copying: Copy = "copy"): ConvexValue {
    if (value === undefined) return null;
    const walk: Value = new Value(undefined, copying);
    const copied = walk.#visitAt(value, "value", level, true);
    walk.#visited(copied);
    if (settled !== undefined && walk.#pending) Value.unsettled(settled);
    if (copied === value) return copied;
    if (walk.#aliasable) Value.freeze(copied);
    return copied;
  }

  /** {@link Measured} */
  static measure(fields: Record<string, unknown>): {
    readonly bytes: number;
    /** {@link Measured} */
    readonly own: number;
    readonly nesting: number;
  } {
    const size = new DocumentSize();
    const walk: Value = new Value(size);
    walk.#visitAt(fields, "value", 0, false);
    return { bytes: size.document, own: size.bytes, nesting: walk.#nesting };
  }

  /** {@link Checked} */
  static nested(nesting: number): string | undefined {
    return nesting > LIMITS.documentNesting
      ? `Document is too nested (nested ${nesting} levels deep > maximum nesting ${LIMITS.documentNesting})`
      : undefined;
  }

  /** {@link Checked} {@link Copied} */
  static object(
    value: unknown,
    level = 0,
    copying: Copy = "copy",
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

  /** {@link Checked} */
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
    // docs/spec/runtime/client.yaml, Copied
    const out: Record<string, unknown> = { ...fields };
    for (const key of Object.getOwnPropertySymbols(out)) Reflect.deleteProperty(out, key);
    for (const key in out) {
      const entry = out[key];
      if (entry === undefined) Reflect.deleteProperty(out, key);
      else if (typeof entry === "object" && entry !== null) Value.put(out, key, Value.clone(entry));
    }
    return out;
  }

  /** {@link Copied} */
  static freeze(value: unknown): Frozen & { readonly depth: number } {
    const walk = new Value();
    return { bytes: walk.#freeze(value, 0), shareable: !walk.#binary, depth: walk.#deepest };
  }

  /** {@link Sorted} */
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

  /** {@link Sorted} */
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

  /** {@link Sorted} */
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
      return compare(left, right);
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

  /** {@link Checked} */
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

  /** {@link Checked} */
  #path(): string {
    let path = this.#root;
    for (const step of this.#trail) path += typeof step === "number" ? `[${step}]` : `.${step}`;
    return path;
  }

  /** {@link Checked} */
  private static crowded(count: number): never {
    throw new EmbeddedInadmissibleError("limitExceeded", {
      message: `Object has too many fields (${count} > maximum number ${LIMITS.objectFields})`,
      convex: true,
    });
  }

  /** {@link Checked} */
  private static tooNested(path: string): never {
    throw new EmbeddedInadmissibleError("limitExceeded", {
      message: `${path}: Value is too nested (nested ${LIMITS.valueNesting + 1} levels deep > maximum nesting ${LIMITS.valueNesting})`,
      convex: true,
    });
  }

  /** {@link Checked} */
  private static unsupportedRoot(value: unknown): never {
    const prototype: { constructor?: { name?: string } } | null =
      value !== null && typeof value === "object" ? Object.getPrototypeOf(value) : null;
    const type = prototype?.constructor?.name;
    const name =
      value instanceof Set ? "Set" : value instanceof Map ? "Map" : type ? `${type} ` : "";
    const shown = value instanceof Set || value instanceof Map ? [...value] : value;
    throw new EmbeddedInvalidArgumentError(
      `${name}${Value.shown(shown)} is not a supported Convex type.`,
      true,
    );
  }

  /** {@link Checked} */
  private static unsupported(value: unknown, path: string): never {
    const prototype: { constructor?: { name?: string } } | null = Object.getPrototypeOf(value);
    const type = prototype?.constructor?.name;
    const name =
      value instanceof Set ? "Set" : value instanceof Map ? "Map" : type ? `${type} ` : "";
    const shown = value instanceof Set || value instanceof Map ? [...value] : value;
    throw new EmbeddedInvalidArgumentError(
      `${name}${Value.shown(shown)} is not a supported Convex type (present at path ${path}). To learn about Convex's supported types, see https://docs.convex.dev/using/types.`,
      true,
    );
  }

  /** {@link Checked} */
  static shown(value: unknown): string {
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

  private verify(value: unknown, path: string, depth: number): asserts value is ConvexValue {
    this.#visitAt(value, path, depth, false);
  }

  /** {@link Checked} {@link Copied} */
  #visitAt(value: unknown, path: string, depth: number, copy: boolean): unknown {
    this.#root = path;
    this.#trail.length = 0;
    return this.#visit(value, depth, copy);
  }

  /** {@link Copied} */
  #visit(value: unknown, depth: number, copy: boolean): unknown {
    this.size?.node(value);
    if (value === null) return value;
    if (value === commitTsPlaceholder) {
      this.#pending = true;
      return value;
    }
    switch (typeof value) {
      case "string":
        if (!Value.wellFormed(value)) {
          throw new EmbeddedInvalidArgumentError(
            `${this.#path()}: string is not valid Unicode (contains an unpaired surrogate).`,
            true,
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
            true,
          );
        }
        return value;
      case "object":
        break;
      case "function":
      case "symbol":
        Value.unsupported(value, this.#path());
      default:
        throw new EmbeddedInvalidArgumentError(
          `${this.#path()} is not a valid Convex value: unexpected ${typeof value}`,
        );
    }
    if (value instanceof ArrayBuffer) {
      this.#aliasable = false;
      return copy ? Value.clone(value) : value;
    }
    if (depth >= LIMITS.valueNesting) Value.tooNested(this.#path());
    this.#nesting = Math.max(this.#nesting, depth + 1);
    const view = Reflect.get(value, Value.view) === true;
    const frozen = Object.isFrozen(value);
    if (!frozen) this.#aliasable = false;
    const shared = frozen && !view && Value.listed(value);
    if (Array.isArray(value)) {
      const { length } = value;
      if (this.#fitted === 0 && length > LIMITS.arrayItems) {
        throw new EmbeddedInadmissibleError("limitExceeded", {
          message: `${this.#path()}: Array length is too long (${length} > maximum length ${LIMITS.arrayItems})`,
          convex: true,
        });
      }
      let out: unknown[] | undefined = copy && !shared ? Array.from({ length }) : undefined;
      for (let index = 0; index < length; index += 1) {
        const entry: unknown = value[index];
        if (entry === undefined)
          throw new EmbeddedInvalidArgumentError(
            `undefined array element at ${this.#path()}[${index}]`,
          );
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
    if (!fields) Value.unsupported(value, this.#path());
    const entries = Object.entries(fields);
    if (this.#fitted === 0 && entries.length > LIMITS.objectFields) {
      const count = entries.filter(([, entry]) => entry !== undefined).length;
      if (count > LIMITS.objectFields) Value.crowded(count);
    }
    const absent = entries.some(([, entry]) => entry === undefined);
    // docs/spec/runtime/client.yaml, Copied
    let out = copy && (!shared || absent) ? Value.#built(entries) : undefined;
    for (const [key, entry] of entries.slice().sort(([left], [right]) => compare(left, right))) {
      if (entry === undefined) continue;
      if (key.length > LIMITS.fieldNameLength)
        throw new EmbeddedInadmissibleError("limitExceeded", {
          message: `Field name ${key} exceeds maximum field name length ${LIMITS.fieldNameLength}.`,
          convex: true,
        });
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
      if (out === undefined && next !== entry) out = Value.#built(entries);
      if (out !== undefined) Value.put(out, key, next);
    }
    if (out !== undefined && this.copying === "freeze") Object.freeze(out);
    return out ?? value;
  }

  /** {@link Checked} */
  #visited(_value: unknown): asserts _value is ConvexValue {}

  /** {@link Copied} */
  static #built(entries: readonly [string, unknown][]): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const [key, entry] of entries) if (entry !== undefined) Value.put(out, key, entry);
    return out;
  }

  /** {@link Copied} */
  private static listed(value: object): boolean {
    const keys = Object.keys(value);
    if (Array.isArray(value) && keys.length !== value.length) return false;
    return keys.every(
      (key, at) =>
        (!Array.isArray(value) || key === String(at)) &&
        Object.hasOwn(Object.getOwnPropertyDescriptor(value, key) ?? {}, "value"),
    );
  }

  #freeze(value: unknown, level: number): number {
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
      this.#binary = true;
      return 24 + value.byteLength;
    }
    this.#deepest = Math.max(this.#deepest, level + 1);
    let bytes: number;
    if (Array.isArray(value)) {
      bytes = 32 + value.length * 8;
      for (const entry of value) bytes += this.#freeze(entry, level + 1);
    } else {
      bytes = 48;
      for (const [key, entry] of Object.entries(value)) {
        bytes += 24 + key.length * 2 + this.#freeze(entry, level + 1);
      }
    }
    Object.freeze(value);
    return bytes;
  }
}

function pending(value: unknown): boolean {
  return value === commitTsPlaceholder || pendingColumn(value) !== undefined;
}

/** {@link Sorted} */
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

/** {@link Sorted} */
function float(a: number, b: number): number {
  if (a < b) return -1;
  if (a > b) return 1;
  if (a === b) return Object.is(a, b) ? 0 : Object.is(a, -0) ? -1 : 1;
  return Number.isNaN(a) ? (Number.isNaN(b) ? 0 : 1) : -1;
}

/** {@link Sorted} */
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

/** {@link Sorted} */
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

/** {@link Names} */
export function fieldRefusal(key: string): string | undefined {
  if (key.startsWith("$")) return `Field name ${key} starts with a '$', which is reserved.`;
  for (let i = 0; i < key.length; i += 1) {
    const charCode = key.charCodeAt(i);
    if (charCode < 32 || charCode >= 127)
      return `Field name ${key} has invalid character '${key[i]}': Field names can only contain non-control ASCII characters`;
  }
  return undefined;
}
