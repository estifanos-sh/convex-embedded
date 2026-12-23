import type { PaginationOptions } from "convex/server";
import {
  Base64,
  CommitTsPlaceholder,
  convexToJson,
  type JSONValue,
  jsonToConvex,
  type Value,
} from "convex/values";
import { Value as Values } from "../../client/value";
import { commitTsPlaceholder } from "../../lib/commit";
import { caught, inadmissible, mistaken } from "../../lib/error";
import { unbase64Buffer, unbase64Length } from "../../lib/base64";
import type { NativeText } from "../engine";
import { LIMITS } from "../../lib/limits";
import { record } from "../../lib/record";
import type { Serial } from "../../../../../docs/spec/mutations/nested.yaml";
import type { Document } from "../../../../../docs/spec/runtime/limits/documents.yaml";
import type { Stale } from "../../../../../docs/spec/runtime/meta.yaml";
import type {
  Checked,
  Installed,
  Spelled,
  Surfaced,
} from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Installed} */
const STRINGIFY = JSON.stringify;
const PARSE = JSON.parse;
const ENTRIES = Object.entries;
const KEYS = Object.keys;
const LISTED = Array.isArray;
const PROTOTYPE = Object.getPrototypeOf;
const SET = Reflect.set;
const DEFINE = Reflect.defineProperty;
const HAS = Object.hasOwn;
const DELETE = Reflect.deleteProperty;
const APPLY = Reflect.apply;
const VIEW = DataView;
const REMOVED = false;
const INT64 = DataView.prototype.getBigInt64;
const FLOAT64 = DataView.prototype.getFloat64;
const SET_INT64 = DataView.prototype.setBigInt64;
const SET_FLOAT64 = DataView.prototype.setFloat64;
const GET = Reflect.get;
const BUFFER = ArrayBuffer;
const SETS = Set;
const MAPS = Map;
/** {@link Spelled} */
const MIN_INT64 = BigInt("-9223372036854775808");
const MAX_INT64 = BigInt("9223372036854775807");
const MAX_IDENTIFIER_LEN = LIMITS.fieldNameLength;
const MAX_VALUE_FOR_ERROR_LEN = 16384;

/** {@link Document} */
type Refused = "plain" | "hosted";

/** {@link Spelled} */
export interface Patched {
  readonly value: JSONValue;
  readonly unset: string[];
}

/** {@link Checked} */
export function refusal(value: unknown): Error | undefined {
  try {
    convexToJson(value as Value);
    return undefined;
  } catch (error) {
    return error instanceof Error ? error : undefined;
  }
}

/** {@link Surfaced} */
export function argsOf(args: unknown): Record<string, unknown> {
  if (args === undefined) return {};
  const fields = record(args);
  const prototype: unknown = fields === undefined ? undefined : PROTOTYPE(fields);
  if (fields === undefined || (prototype !== Object.prototype && prototype !== null)) {
    throw new Error(
      `The arguments to a Convex function must be an object. Received: ${String(args)}`,
    );
  }
  return fields;
}

/** {@link Serial} {@link Spelled} */
export function captured(
  value: unknown,
  refused: Refused = "plain",
  visit?: (object: Record<string, JSONValue>) => void,
): JSONValue {
  try {
    return walked(value, visit);
  } catch (error) {
    if (error instanceof Unwound) throw new Error(error.text(value));
    throw refused === "hosted" ? hosted(error) : error;
  }
}

/** {@link Spelled} */
function walked(
  value: unknown,
  visit: ((object: Record<string, JSONValue>) => void) | undefined,
): JSONValue {
  if (value === undefined) throw new Unwound({ kind: "undefined" });
  if (value === null) return value;
  if (typeof value === "bigint") {
    if (value < MIN_INT64 || MAX_INT64 < value)
      throw new Error(`BigInt ${value} does not fit into a 64-bit signed integer.`);
    return { $integer: octets(SET_INT64, value) };
  }
  if (typeof value === "number") {
    if (
      value === value &&
      value !== Infinity &&
      value !== -Infinity &&
      (value !== 0 || 1 / value > 0)
    )
      return value;
    return { $float: octets(SET_FLOAT64, value) };
  }
  if (typeof value === "boolean" || typeof value === "string") return value;
  if (value instanceof BUFFER) return { $bytes: Base64.fromByteArray(new Uint8Array(value)) };
  if (value instanceof CommitTsPlaceholder) return { $commitTs: null };
  if (LISTED(value)) {
    const items: unknown[] = value;
    const out: JSONValue[] = [];
    out.length = items.length;
    let at = 0;
    try {
      for (; at < out.length; at += 1) if (at in items) out[at] = walked(items[at], visit);
      return out;
    } catch (error) {
      if (error instanceof Unwound) error.within(`[${at}]`);
      throw error;
    }
  }
  if (value instanceof SETS) throw new Unwound(shown("Set", [...value]));
  if (value instanceof MAPS) throw new Unwound(shown("Map", [...value]));
  if (!simple(value)) {
    const named = property(property(value, "constructor"), "name");
    throw new Unwound(shown(named ? [named, " "].join("") : "", value));
  }
  const fields: object = Object(value);
  const entries = sorted(ENTRIES(fields));
  const out: Record<string, JSONValue> = {};
  let key = "";
  try {
    for (let at = 0; at < entries.length; at += 1) {
      const entry = entries[at];
      if (entry === undefined) continue;
      key = entry[0];
      if (entry[1] === undefined) continue;
      validated(key);
      out[key] = walked(entry[1], visit);
    }
  } catch (error) {
    if (error instanceof Unwound) error.within(`.${key}`);
    throw error;
  }
  visit?.(out);
  return out;
}

/** {@link Spelled} */
function simple(value: unknown): boolean {
  const object = typeof value === "object";
  const prototype: unknown = PROTOTYPE(value);
  const plain =
    prototype === null ||
    prototype === Object.prototype ||
    property(property(prototype, "constructor"), "name") === "Object";
  return object && plain;
}

/** {@link Spelled} */
function validated(key: string): void {
  if (key.length > MAX_IDENTIFIER_LEN)
    throw new Error(`Field name ${key} exceeds maximum field name length ${MAX_IDENTIFIER_LEN}.`);
  if (key.startsWith("$"))
    throw new Error(`Field name ${key} starts with a '$', which is reserved.`);
  for (let at = 0; at < key.length; at += 1) {
    const code = key.charCodeAt(at);
    if (code < 32 || code >= 127)
      throw new Error(
        `Field name ${key} has invalid character '${key[at]}': Field names can only contain non-control ASCII characters`,
      );
  }
}

/** {@link Spelled} */
function sorted(entries: [string, unknown][]): [string, unknown][] {
  const n = entries.length;
  let at = 1;
  for (; at < n; at += 1) {
    const before = entries[at - 1];
    const entry = entries[at];
    if (before === undefined || entry === undefined || before[0] > entry[0]) break;
  }
  if (at >= n) return entries;
  let order = entries;
  let spare: [string, unknown][] = [];
  for (let width = 1; width < n; width *= 2) {
    for (let low = 0; low < n; low += 2 * width) {
      const middle = low + width < n ? low + width : n;
      const high = low + 2 * width < n ? low + 2 * width : n;
      let left = low;
      let right = middle;
      for (let into = low; into < high; into += 1) {
        const a = order[left];
        const b = order[right];
        if (
          a !== undefined &&
          left < middle &&
          (right >= high || b === undefined || a[0] <= b[0])
        ) {
          spare[into] = a;
          left += 1;
        } else if (b !== undefined) {
          spare[into] = b;
          right += 1;
        }
      }
    }
    [order, spare] = [spare, order];
  }
  return order;
}

/** {@link Spelled} */
function property(value: unknown, key: string): unknown {
  return value === null || value === undefined ? undefined : GET(Object(value), key, value);
}

/** {@link Spelled} */
function octets(set: typeof SET_INT64 | typeof SET_FLOAT64, value: bigint | number): string {
  const view = new VIEW(new ArrayBuffer(8));
  APPLY(set, view, [0, value, true]);
  return Base64.fromByteArray(new Uint8Array(view.buffer));
}

/** {@link Spelled} */
function shown(typeName: string, value: unknown): Refusal {
  return { kind: "unsupported", shown: `${typeName}${stringifyValueForError(value)}` };
}

/** {@link Spelled} */
type Refusal = { readonly kind: "undefined" } | { readonly kind: "unsupported"; shown: string };

/** {@link Spelled} */
class Unwound {
  readonly #within: string[] = [];
  readonly refusal: Refusal;

  constructor(refusal: Refusal) {
    this.refusal = refusal;
  }

  within(segment: string): void {
    this.#within[this.#within.length] = segment;
  }

  text(original: unknown): string {
    let context = "";
    for (let at = this.#within.length - 1; at >= 0; at -= 1) context += this.#within[at];
    const types =
      "To learn about Convex's supported types, see https://docs.convex.dev/using/types.";
    if (this.refusal.kind === "undefined") {
      const contextText =
        context &&
        ` (present at path ${context} in original object ${stringifyValueForError(original)})`;
      return `undefined is not a valid Convex value${contextText}. ${types}`;
    }
    return context
      ? `${this.refusal.shown} is not a supported Convex type (present at path ${context} in original object ${stringifyValueForError(original)}). ${types}`
      : `${this.refusal.shown} is not a supported Convex type.`;
  }
}

/** {@link Spelled} */
function stringifyValueForError(value: unknown): string {
  const str = STRINGIFY(value, (_key, value2: unknown) => {
    if (value2 === undefined) return "undefined";
    if (typeof value2 === "function") return "[Function]";
    if (typeof value2 === "symbol") return String(value2);
    if (typeof value2 === "bigint") return `${value2.toString()}n`;
    return value2;
  });
  if (str.length > MAX_VALUE_FOR_ERROR_LEN) {
    const rest = "[...truncated]";
    let truncateAt = MAX_VALUE_FOR_ERROR_LEN - rest.length;
    const codePoint = str.codePointAt(truncateAt - 1);
    if (codePoint !== undefined && codePoint > 65535) truncateAt -= 1;
    return str.substring(0, truncateAt) + rest;
  }
  return str;
}

/** {@link Spelled} */
export function present(key: string, value: unknown): Record<string, JSONValue> {
  return value === undefined ? {} : { [key]: captured(value) };
}

/** {@link Serial} {@link Spelled} */
export function patched(value: unknown, refused: Refused = "plain"): Patched {
  const fields = Values.plain(value);
  if (fields === undefined || LISTED(value)) return { value: captured(value, refused), unset: [] };
  const taken: Record<string, unknown> = {};
  const unset: string[] = [];
  const entries = ENTRIES(fields);
  for (let at = 0; at < entries.length; at += 1) {
    const entry = entries[at];
    if (entry === undefined) continue;
    if (entry[1] === undefined) unset[unset.length] = entry[0];
    Values.put(taken, entry[0], entry[1] === undefined ? REMOVED : entry[1]);
  }
  const echoed = (): unknown => {
    const own = fields["toJSON"];
    return typeof own === "function" ? APPLY(own, fields, [""]) : fields;
  };
  if (HAS(taken, "toJSON")) {
    const first = taken["toJSON"];
    DEFINE(taken, "toJSON", {
      get: () => {
        DEFINE(taken, "toJSON", { get: () => echoed });
        return first;
      },
    });
  } else DEFINE(taken, "toJSON", { value: echoed });
  const json = captured(taken, refused);
  for (let at = 0; at < unset.length; at += 1) DELETE(Object(json), unset[at]);
  return { value: json, unset };
}

/** {@link Serial} {@link Spelled} */
export function copied<T>(value: T, absent: "dropped" | "kept", refused: Refused): T;
export function copied(value: unknown, absent: "dropped" | "kept", refused: Refused): unknown {
  if (absent === "dropped") return read(snapshot(captured(value, refused)));
  const taken = patched(value, refused);
  const out = read(snapshot(taken.value));
  for (let at = 0; at < taken.unset.length; at += 1) SET(Object(out), taken.unset[at], undefined);
  return out;
}

/** {@link Spelled} */
function snapshot(json: JSONValue): JSONValue {
  return PARSE(STRINGIFY(json));
}

/** {@link Serial} */
export function called(args: unknown): JSONValue {
  return captured(argsOf(args));
}

/** {@link Serial} */
export function argued(args: unknown): Record<string, unknown> {
  return copied(argsOf(args), "dropped", "plain");
}

/** {@link Spelled} */
export function sized(json: JSONValue, text: Pick<NativeText, "size">): number {
  const open: JSONValue[] = [json];
  let bytes = 0;
  for (let at = 0; at < open.length; at += 1) {
    const value = open[at];
    if (typeof value === "string") bytes += 2 + text.size(value);
    else if (typeof value === "number") bytes += 9;
    else if (value === null || typeof value !== "object") bytes += 1;
    else if (LISTED(value)) {
      bytes += 2;
      for (let item = 0; item < value.length; item += 1) open[open.length] = value[item] ?? null;
    } else {
      const keys = KEYS(value);
      const first = keys[0];
      const held = first === undefined ? undefined : value[first];
      if (first !== undefined && first[0] === "$") {
        bytes += first === "$bytes" && typeof held === "string" ? 2 + unbase64Length(held) : 9;
        continue;
      }
      bytes += 2;
      for (let key = 0; key < keys.length; key += 1) {
        const name = keys[key];
        if (name === undefined) continue;
        bytes += name.length + 1;
        open[open.length] = value[name] ?? null;
      }
    }
  }
  return bytes;
}

/** {@link Document} */
function hosted(error: unknown): unknown {
  if (!(error instanceof Error) || !error.message.startsWith("Field name ")) return error;
  return caught(
    error.message.includes(" exceeds maximum field name length ")
      ? inadmissible("limitExceeded", error.message)
      : mistaken(error.message),
  );
}

/** {@link Installed} */
function read(json: JSONValue): unknown {
  if (json === null || typeof json !== "object") return json;
  if (LISTED(json)) {
    const out: unknown[] = json;
    for (let at = 0; at < json.length; at += 1) {
      const item = json[at];
      if (item !== undefined) out[at] = read(item);
    }
    return out;
  }
  const keys = KEYS(json);
  const first = keys[0];
  if (keys.length === 1 && first !== undefined && first[0] === "$")
    return tagged(first, json[first]) ?? jsonToConvex(json);
  for (let at = 0; at < keys.length; at += 1) {
    const key = keys[at];
    if (key !== undefined && !field(key)) return jsonToConvex(json);
  }
  const out: Record<string, unknown> = json;
  for (let at = 0; at < keys.length; at += 1) {
    const key = keys[at];
    const entry = key === undefined ? undefined : json[key];
    if (key !== undefined && entry !== undefined) out[key] = read(entry);
  }
  return out;
}

/** {@link Installed} */
function tagged(key: string, held: unknown): unknown {
  if (key === "$commitTs") return held === null ? commitTsPlaceholder : undefined;
  if (typeof held !== "string") return undefined;
  let buffer: ArrayBuffer;
  try {
    buffer = unbase64Buffer(held);
  } catch {
    return undefined;
  }
  if (key === "$bytes") return buffer;
  if (buffer.byteLength !== 8) return undefined;
  const view = new VIEW(buffer);
  if (key === "$integer") return APPLY(INT64, view, [0, true]);
  if (key !== "$float") return undefined;
  const float: number = APPLY(FLOAT64, view, [0, true]);
  const special =
    float !== float || float === Infinity || float === -Infinity || (float === 0 && 1 / float < 0);
  return special ? float : undefined;
}

/** {@link Installed} */
function field(key: string): boolean {
  if (key.length > LIMITS.fieldNameLength || key[0] === "$") return false;
  for (let at = 0; at < key.length; at += 1) {
    const char = key[at];
    if (char === undefined || char < " " || char > "~") return false;
  }
  return true;
}

/** {@link Spelled} */
export function spelled(value: unknown): string {
  return STRINGIFY(convexToJson(value as Value));
}

/** {@link Stale} */
export function staled(
  kind: "query" | "mutation",
  options: { readonly useStaleSnapshot?: boolean } | undefined,
): boolean {
  const stale = Boolean(options?.useStaleSnapshot);
  if (stale && kind === "query")
    throw new Error("`useStaleSnapshot` is only supported in mutations, not queries.");
  return stale;
}

/** {@link Serial} */
export function limited<Limits extends object>(
  limits: Limits | undefined,
): { transactionLimits?: Limits } {
  for (const [name, limit] of Object.entries(limits ?? {}))
    if (limit !== undefined && !(Number.isInteger(limit) && Number(limit) >= 0))
      throw new Error(`transactionLimits.${name} must be a non-negative integer`);
  return limits ? { transactionLimits: { ...limits } } : {};
}

/** {@link Serial} */
export function paged(options: PaginationOptions): PaginationOptions;
export function paged(options: unknown): unknown;
export function paged(options: unknown): unknown {
  const fields = record(options);
  if (fields === undefined) return options;
  const { numItems, cursor, endCursor, maximumRowsRead, maximumBytesRead } = fields;
  return { numItems, cursor, endCursor, maximumRowsRead, maximumBytesRead };
}

/** {@link Checked} */
export function decodeValue(input: unknown): Value | undefined {
  if (
    input === null ||
    typeof input === "bigint" ||
    typeof input === "number" ||
    typeof input === "boolean" ||
    typeof input === "string" ||
    input instanceof ArrayBuffer
  )
    return input;
  if (Array.isArray(input)) {
    const out: Value[] = [];
    for (const entry of input) {
      const value = decodeValue(entry);
      if (value === undefined) return undefined;
      out.push(value);
    }
    return out;
  }
  if (typeof input !== "object") return undefined;
  const out: Record<string, Value> = {};
  for (const [key, entry] of Object.entries(input)) {
    const value = decodeValue(entry);
    if (value === undefined) return undefined;
    Object.defineProperty(out, key, {
      value,
      enumerable: true,
      writable: true,
      configurable: true,
    });
  }
  return out;
}
