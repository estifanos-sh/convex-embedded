import { compareValues, ConvexError, convexToJson, jsonToConvex } from "convex/values";
import type { JSONValue, Value } from "convex/values";
import { hasPendingCommitTs, isPendingCommitTs, markPendingTree } from "./pending";
import { isPendingCommitTsColumn } from "../storage/types";

const normalized = new WeakSet<object>();
const shareableNormalized = new WeakSet<object>();

const MAX_FIELD_NAME_LENGTH = 1024;
const MIN_INT64 = -(1n << 63n);
const MAX_INT64 = (1n << 63n) - 1n;
const MAX_ARRAY_LENGTH = 8192;
const MAX_OBJECT_FIELDS = 1024;
const MAX_NESTING_DEPTH = 16;

const HAS_IS_WELL_FORMED =
  typeof (String.prototype as { isWellFormed?: () => boolean }).isWellFormed === "function";

function assertWellFormed(value: string, path: string): void {
  if (HAS_IS_WELL_FORMED && !(value as unknown as { isWellFormed(): boolean }).isWellFormed()) {
    throw new Error(`${path}: string is not valid Unicode (contains an unpaired surrogate).`);
  }
}

export interface FrozenNormalizedTree {
  bytes: number;
  shareable: boolean;
}

export function encode(value: unknown): string {
  const ready = isNormalized(value) ? value : normalizeCopy(value);
  return JSON.stringify(convexToJson(ready as Value));
}

export function decode(value: string): unknown {
  return fromJson(JSON.parse(value) as JSONValue);
}

export function fromJson(value: JSONValue): unknown {
  return jsonToConvex(value);
}

export function encodeError(error: unknown): string {
  if (error instanceof ConvexError) {
    try {
      return JSON.stringify({
        data: convexToJson(normalizeCopy(error.data) as Value),
        kind: "convex",
      });
    } catch {}
  }
  if (error instanceof Error) {
    return JSON.stringify({ kind: "error", message: error.message, name: error.name });
  }
  return JSON.stringify({ kind: "error", message: String(error), name: "Error" });
}

export function decodeError(encoded: string): Error {
  let parsed: { data?: JSONValue; kind?: string; message?: string; name?: string };
  try {
    parsed = JSON.parse(encoded) as typeof parsed;
  } catch {
    return new Error(encoded);
  }
  if (parsed.kind === "convex") {
    return new ConvexError(fromJson(parsed.data ?? null) as string);
  }
  const error = new Error(parsed.message ?? encoded);
  if (parsed.name) error.name = parsed.name;
  return error;
}

export function isNormalized(value: unknown): boolean {
  if (value === null) return true;
  if (isPendingCommitTs(value)) return true;
  if (typeof value !== "object") return typeof value !== "bigint";
  return normalized.has(value);
}

export function normalizeCopy(value: unknown): unknown {
  if (isShareableNormalized(value)) return value;
  const out = normalizeCopyInner(value, true, "value", 0);
  return markNormalized(out);
}

function markNormalized<T>(value: T): T {
  if (typeof value === "object" && value !== null) normalized.add(value);
  return value;
}

export function freezeNormalizedTree(value: unknown): boolean {
  if (value === null || typeof value !== "object") return true;
  if (isPendingCommitTs(value)) return true;
  markNormalized(value);
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return false;
  let shareable = true;
  if (Array.isArray(value)) {
    for (const entry of value) {
      if (!freezeNormalizedTree(entry)) shareable = false;
    }
  } else {
    for (const entry of Object.values(value)) {
      if (!freezeNormalizedTree(entry)) shareable = false;
    }
  }
  Object.freeze(value);
  if (shareable) shareableNormalized.add(value);
  return shareable;
}

/**
 * Tracks whether the subtree currently being walked is free of binary, which is
 * the only thing `shareable` has ever meant. It is a module-level accumulator
 * rather than a returned field because the walk visits every node of every
 * cached row, and returning a record per node made the allocation — not the
 * freeze — the dominant cost of caching a page. Each frame saves and restores
 * it so an object holding binary cannot mark its siblings unshareable.
 */
let subtreeShareable = true;

export function freezeNormalizedTreeWithEstimate(value: unknown): FrozenNormalizedTree {
  subtreeShareable = true;
  const bytes = estimateFrozenBytes(value);
  return { bytes, shareable: subtreeShareable };
}

function estimateFrozenBytes(value: unknown): number {
  if (value === undefined || value === null) return 16;
  switch (typeof value) {
    case "boolean":
      return 8;
    case "bigint":
      return 16;
    case "number":
      return 8;
    case "string":
      return 24 + value.length * 2;
    case "object":
      break;
    default:
      return 16;
  }
  if (isPendingCommitTs(value)) return 16;
  if (value instanceof ArrayBuffer) {
    markNormalized(value);
    subtreeShareable = false;
    return 24 + value.byteLength;
  }
  if (ArrayBuffer.isView(value)) {
    markNormalized(value);
    subtreeShareable = false;
    return 24 + value.byteLength;
  }
  return freezeNormalizedObjectWithEstimate(value as object);
}

function freezeNormalizedObjectWithEstimate(value: object): number {
  markNormalized(value);
  const enclosing = subtreeShareable;
  subtreeShareable = true;
  let bytes: number;
  if (Array.isArray(value)) {
    bytes = 32 + value.length * 8;
    for (const entry of value) bytes += estimateFrozenBytes(entry);
  } else {
    bytes = 48;
    for (const key of Object.keys(value)) {
      bytes += 24 + key.length * 2 + estimateFrozenBytes((value as Record<string, unknown>)[key]);
    }
  }
  Object.freeze(value);
  if (subtreeShareable) shareableNormalized.add(value);
  subtreeShareable = enclosing && subtreeShareable;
  return bytes;
}

function isShareableNormalized(value: unknown): boolean {
  return typeof value === "object" && value !== null && shareableNormalized.has(value);
}

function normalizeCopyInner(
  value: unknown,
  topLevel: boolean,
  path: string,
  depth: number,
): unknown {
  if (value === undefined) return topLevel ? null : undefined;
  if (value === null) return null;
  if (isPendingCommitTs(value)) return value;
  switch (typeof value) {
    case "string":
      assertWellFormed(value, path);
      return value;
    case "boolean":
    case "number":
      return value;
    case "bigint":
      if (value < MIN_INT64 || value > MAX_INT64) {
        throw new Error(`${path}: BigInt ${value} does not fit into a 64-bit signed integer.`);
      }
      return value;
    case "object":
      break;
    default:
      throw new Error(`${path} is not a valid Convex value: unexpected ${typeof value}`);
  }
  // A shareable value is frozen and holds no binary, so handing it back cannot
  // let a caller mutate state anyone else can see — the same reasoning
  // `normalizeCopy` already applies to the root. Without it, a result assembled
  // from cached rows is deep-copied on every read that validates a return value,
  // rebuilding objects that are already immutable.
  if (isShareableNormalized(value)) return value;
  if (depth > MAX_NESTING_DEPTH) {
    throw new Error(`${path}: value nests deeper than the maximum ${MAX_NESTING_DEPTH} levels.`);
  }
  if (value instanceof ArrayBuffer) return markNormalized(value.slice(0));
  if (ArrayBuffer.isView(value)) {
    return markNormalized(
      new Uint8Array(value.buffer, value.byteOffset, value.byteLength).slice().buffer,
    );
  }
  if (Array.isArray(value)) {
    if (value.length > MAX_ARRAY_LENGTH) {
      throw new Error(
        `${path}: array has ${value.length} values, exceeding the maximum ${MAX_ARRAY_LENGTH}.`,
      );
    }
    let pending = false;
    const out = value.map((entry, index) => {
      if (entry === undefined) throw new Error(`undefined array element at ${path}[${index}]`);
      const normalized = normalizeCopyInner(entry, false, `${path}[${index}]`, depth + 1);
      pending ||= hasPendingCommitTs(normalized);
      return normalized;
    });
    return markPendingTree(markNormalized(out), pending);
  }
  if (!isSimpleObject(value)) throw new Error(`${path} must be a plain Convex object`);

  const out: Record<string, unknown> = {};
  let pending = false;
  let fields = 0;
  for (const [key, v] of Object.entries(value)) {
    if (v === undefined) continue;
    assertFieldName(key, path);
    if ((fields += 1) > MAX_OBJECT_FIELDS) {
      throw new Error(`${path}: object has more than the maximum ${MAX_OBJECT_FIELDS} fields.`);
    }
    const normalized = normalizeCopyInner(v, false, `${path}.${key}`, depth + 1);
    pending ||= hasPendingCommitTs(normalized);
    out[key] = normalized;
  }
  return markPendingTree(markNormalized(out), pending);
}

export function assertValueWalk(value: unknown, path: string): void {
  if (isNormalized(value)) return;
  assertValueInner(value, true, path, 0);
}

function assertValueInner(value: unknown, topLevel: boolean, path: string, depth: number): void {
  if (value === undefined) {
    if (!topLevel) throw new Error(`${path} is undefined, which is not a valid Convex value`);
    return;
  }
  if (value === null) return;
  if (isPendingCommitTs(value)) return;
  switch (typeof value) {
    case "string":
      assertWellFormed(value, path);
      return;
    case "boolean":
    case "number":
      return;
    case "bigint":
      if (value < MIN_INT64 || value > MAX_INT64) {
        throw new Error(`${path}: BigInt ${value} does not fit into a 64-bit signed integer.`);
      }
      return;
    case "object":
      break;
    default:
      throw new Error(`${path} is not a valid Convex value: unexpected ${typeof value}`);
  }
  if (depth > MAX_NESTING_DEPTH) {
    throw new Error(`${path}: value nests deeper than the maximum ${MAX_NESTING_DEPTH} levels.`);
  }
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return;
  if (Array.isArray(value)) {
    if (value.length > MAX_ARRAY_LENGTH) {
      throw new Error(
        `${path}: array has ${value.length} values, exceeding the maximum ${MAX_ARRAY_LENGTH}.`,
      );
    }
    value.forEach((entry, index) => {
      if (entry === undefined) throw new Error(`undefined array element at ${path}[${index}]`);
      assertValueInner(entry, false, `${path}[${index}]`, depth + 1);
    });
    return;
  }
  if (!isSimpleObject(value)) throw new Error(`${path} must be a plain Convex object`);
  let fields = 0;
  for (const [key, v] of Object.entries(value)) {
    if (v === undefined) continue;
    assertFieldName(key, path);
    if ((fields += 1) > MAX_OBJECT_FIELDS) {
      throw new Error(`${path}: object has more than the maximum ${MAX_OBJECT_FIELDS} fields.`);
    }
    assertValueInner(v, false, `${path}.${key}`, depth + 1);
  }
}

function assertFieldName(key: string, path: string): void {
  if (key.length === 0) {
    throw new Error(`${path}: field names must be nonempty.`);
  }
  if (key.length > MAX_FIELD_NAME_LENGTH) {
    throw new Error(
      `${path}: field name ${key} exceeds maximum field name length ${MAX_FIELD_NAME_LENGTH}.`,
    );
  }
  if (key.startsWith("$")) {
    throw new Error(`${path}: field name ${key} starts with a '$', which is reserved.`);
  }
  for (let i = 0; i < key.length; i += 1) {
    const charCode = key.charCodeAt(i);
    if (charCode < 32 || charCode >= 127) {
      throw new Error(
        `${path}: field name ${key} has invalid character '${key[i]}': field names can only contain non-control ASCII characters`,
      );
    }
  }
}

export function reviveDoc(doc: Record<string, unknown>): void {
  let pending = false;
  for (const key of Object.keys(doc)) {
    const revived = reviveValue(doc[key]);
    pending ||= hasPendingCommitTs(revived);
    doc[key] = revived;
  }
  markPendingTree(doc, pending);
}

function reviveValue(value: unknown): unknown {
  if (value === null || typeof value !== "object") return value;
  if (Array.isArray(value)) {
    let pending = false;
    for (let i = 0; i < value.length; i += 1) {
      const revived = reviveValue(value[i]);
      pending ||= hasPendingCommitTs(revived);
      value[i] = revived;
    }
    return markPendingTree(value, pending);
  }
  const record = value as Record<string, unknown>;
  const keys = Object.keys(record);
  if (keys.length === 1 && keys[0].startsWith("$")) {
    return fromJson(record as JSONValue);
  }
  let pending = false;
  for (const key of keys) {
    const revived = reviveValue(record[key]);
    pending ||= hasPendingCommitTs(revived);
    record[key] = revived;
  }
  return markPendingTree(record, pending);
}

export function cloneTree<T>(value: T): T {
  return markNormalized(cloneTreeInner(value)) as T;
}

function cloneTreeInner(value: unknown): unknown {
  if (value === null || typeof value !== "object") return value;
  if (isPendingCommitTs(value)) return value;
  if (value instanceof ArrayBuffer) return markNormalized(value.slice(0));
  if (Array.isArray(value)) {
    const out = value.map(cloneTreeInner);
    return markPendingTree(markNormalized(out), value.some(hasPendingCommitTs));
  }
  const out: Record<string, unknown> = {};
  let pending = false;
  for (const [key, v] of Object.entries(value)) {
    const copied = cloneTreeInner(v);
    pending ||= hasPendingCommitTs(copied);
    out[key] = copied;
  }
  return markPendingTree(markNormalized(out), pending);
}

export function normalizeObject(value: Record<string, unknown>): Record<string, unknown> {
  const out = normalizeCopy(value);
  if (!isSimpleObject(out)) throw new Error("expected a Convex object");
  return out;
}

export function equals(a: unknown, b: unknown): boolean {
  // `Object.is` rather than `===`, because the two disagree exactly where this
  // has to be careful: `-0 === 0` is true while `compareValues` orders them
  // apart, so `===` would report a difference as equality. `Object.is` splits
  // them, and agrees with `compareValues` that a NaN equals itself.
  if (Object.is(a, b)) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let index = 0; index < a.length; index += 1) {
      if (!Object.is(a[index], b[index])) return compare(a, b) === 0;
    }
    // Every element is the same value, so the arrays are equal without walking
    // their fields — which is the ordinary case for a rerun whose rows came
    // back from the read cache unchanged.
    return true;
  }
  return compare(a, b) === 0;
}

export function compare(a: unknown, b: unknown): number {
  const aPending = isPendingCommitTs(a) || isPendingCommitTsColumn(a as never);
  const bPending = isPendingCommitTs(b) || isPendingCommitTsColumn(b as never);
  const maxInt64 = (1n << 63n) - 1n;
  if (aPending) {
    if (bPending) return 0;
    if (b === maxInt64) return -1;
    return compareValues(maxInt64, b as Value | undefined);
  }
  if (bPending) {
    if (a === maxInt64) return 1;
    return compareValues(a as Value | undefined, maxInt64);
  }
  return compareValues(a as Value | undefined, b as Value | undefined);
}

export function isSimpleObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null) return false;
  const prototype = Object.getPrototypeOf(value) as { constructor?: { name?: string } } | null;
  return (
    prototype === null || prototype === Object.prototype || prototype.constructor?.name === "Object"
  );
}
