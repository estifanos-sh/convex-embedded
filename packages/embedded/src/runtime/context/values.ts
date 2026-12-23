import type { PaginationOptions } from "convex/server";
import { convexToJson, type JSONValue, jsonToConvex, type Value } from "convex/values";
import { fieldRefusal, Value as Values } from "../../client/value";
import { unbase64Buffer } from "../../lib/base64";
import { commitTsPlaceholder } from "../../lib/commit";
import { hostedError, inadmissible } from "../../lib/error";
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
const APPLY = Reflect.apply;
const VIEW = DataView;
const INT64 = DataView.prototype.getBigInt64;
const FLOAT64 = DataView.prototype.getFloat64;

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
export function captured(value: unknown, refused: Refused = "plain"): JSONValue {
  try {
    return convexToJson(value as Value);
  } catch (error) {
    throw refused === "hosted" ? hosted(error) : error;
  }
}

/** {@link Spelled} */
export function present(key: string, value: unknown): Record<string, JSONValue> {
  return value === undefined ? {} : { [key]: captured(value) };
}

/** {@link Serial} {@link Spelled} */
export function patched(value: unknown, refused: Refused = "plain"): Patched {
  const fields = Values.plain(value);
  if (fields === undefined || LISTED(value)) return { value: captured(value, refused), unset: [] };
  const defined: Record<string, unknown> = {};
  const unset: string[] = [];
  const entries = ENTRIES(fields);
  for (let at = 0; at < entries.length; at += 1) {
    const entry = entries[at];
    if (entry === undefined) continue;
    if (entry[1] === undefined) unset[unset.length] = entry[0];
    else Values.put(defined, entry[0], entry[1]);
  }
  for (let at = 0; at < unset.length; at += 1) {
    const key = unset[at];
    if (key !== undefined) named(key, refused);
  }
  return { value: captured(defined, refused), unset };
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

/** {@link Serial} {@link Document} */
function named(key: string, refused: Refused): void {
  if (key.length > LIMITS.fieldNameLength) {
    const message = `Field name ${key} exceeds maximum field name length ${LIMITS.fieldNameLength}.`;
    throw refused === "hosted" ? inadmissible("limitExceeded", message) : new Error(message);
  }
  const refusal = fieldRefusal(key);
  if (refusal !== undefined)
    throw refused === "hosted"
      ? hostedError("EMBEDDED_INVALID_ARGUMENT", refusal)
      : new Error(refusal);
}

/** {@link Document} */
function hosted(error: unknown): unknown {
  if (!(error instanceof Error) || !error.message.startsWith("Field name ")) return error;
  return error.message.includes(" exceeds maximum field name length ")
    ? inadmissible("limitExceeded", error.message)
    : hostedError("EMBEDDED_INVALID_ARGUMENT", error.message);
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
