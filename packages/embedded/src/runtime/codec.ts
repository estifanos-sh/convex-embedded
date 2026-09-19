import { record } from "../lib/record";
import {
  CommitTsPlaceholder,
  compareValues,
  ConvexError,
  convexToJson,
  jsonToConvex,
} from "convex/values";
import type { JSONValue, Value } from "convex/values";
import { commitTsPlaceholder, hasPendingCommitTs, markPendingTree } from "./pending";
import { pendingColumn } from "../storage/types";

const checkedTrees = new WeakSet<object>();
const shareableChecked = new WeakSet<object>();

const MAX_FIELD_NAME_LENGTH = 1024;
const MIN_INT64 = -(1n << 63n);
const MAX_INT64 = (1n << 63n) - 1n;
const MAX_ARRAY_LENGTH = 8192;
const MAX_OBJECT_FIELDS = 1024;
const MAX_NESTING_DEPTH = 16;

// Hermes has no isWellFormed; a string it cannot check is admitted.
const HAS_IS_WELL_FORMED = typeof String.prototype.isWellFormed === "function";

function assertWellFormed(value: string, path: string): void {
  if (HAS_IS_WELL_FORMED && !value.isWellFormed()) {
    throw new Error(`${path}: string is not valid Unicode (contains an unpaired surrogate).`);
  }
}

export interface FrozenNormalizedTree {
  bytes: number;
  shareable: boolean;
}

export function encode(value: unknown): string {
  return JSON.stringify(jsonValue(value));
}

/** The value's Convex JSON; an unchecked tree is checked on the way. */
export function jsonValue(value: unknown): JSONValue {
  return convexToJson(checked(value) ?? check(value));
}

export function decode(value: string): Value {
  return jsonToConvex(json(value));
}

/** Parsed JSON text: without a reviver, `JSON.parse` yields nothing outside `JSONValue`. */
export function json(text: string): JSONValue {
  return JSON.parse(text) as JSONValue;
}

export function encodeError(error: unknown): string {
  if (error instanceof ConvexError) {
    try {
      return JSON.stringify({
        data: convexToJson(check(error.data)),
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
  let value: JSONValue;
  try {
    value = json(encoded);
  } catch {
    return new Error(encoded);
  }
  const parsed = typeof value === "object" && value !== null && !Array.isArray(value) ? value : {};
  if (parsed.kind === "convex") return new ConvexError(jsonToConvex(parsed.data ?? null));
  const error = new Error(typeof parsed.message === "string" ? parsed.message : encoded);
  if (typeof parsed.name === "string" && parsed.name) error.name = parsed.name;
  return error;
}

// A tree `check` has produced or `freezeChecked` has walked is a Convex value by construction;
// `checked` is the one place that claims so, and `compare` the one place a value the store or a
// handler already holds is handed to Convex's ordering without a walk.
/** The value when it is already a checked Convex value, else `undefined`. */
export function checked(value: unknown): Value | undefined {
  switch (typeof value) {
    case "string":
    case "number":
    case "boolean":
      return value;
    case "object":
      if (value === null) return null;
      if (value === commitTsPlaceholder) return commitTsPlaceholder;
      return checkedTrees.has(value) ? (value as Value) : undefined;
    default:
      return undefined;
  }
}

export function check(value: unknown): Value {
  const known = checked(value);
  if (typeof known === "object" && known !== null && shareableChecked.has(known)) return known;
  return markChecked(value === undefined ? null : checkInner(value, "value", 0));
}

function markChecked<T>(value: T): T {
  if (typeof value === "object" && value !== null) checkedTrees.add(value);
  return value;
}

export function freezeChecked(value: unknown): boolean {
  if (value === null || typeof value !== "object") return true;
  if (value === commitTsPlaceholder) return true;
  markChecked(value);
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return false;
  let shareable = true;
  if (Array.isArray(value)) {
    for (const entry of value) {
      if (!freezeChecked(entry)) shareable = false;
    }
  } else {
    for (const entry of Object.values(value)) {
      if (!freezeChecked(entry)) shareable = false;
    }
  }
  Object.freeze(value);
  if (shareable) shareableChecked.add(value);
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

export function freezeCheckedWithEstimate(value: unknown): FrozenNormalizedTree {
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
  if (value === commitTsPlaceholder) return 16;
  if (value instanceof ArrayBuffer) {
    markChecked(value);
    subtreeShareable = false;
    return 24 + value.byteLength;
  }
  if (ArrayBuffer.isView(value)) {
    markChecked(value);
    subtreeShareable = false;
    return 24 + value.byteLength;
  }
  return freezeNormalizedObjectWithEstimate(value);
}

function freezeNormalizedObjectWithEstimate(value: object): number {
  markChecked(value);
  const enclosing = subtreeShareable;
  subtreeShareable = true;
  let bytes: number;
  if (Array.isArray(value)) {
    bytes = 32 + value.length * 8;
    for (const entry of value) bytes += estimateFrozenBytes(entry);
  } else {
    bytes = 48;
    for (const [key, entry] of Object.entries(value)) {
      bytes += 24 + key.length * 2 + estimateFrozenBytes(entry);
    }
  }
  Object.freeze(value);
  if (subtreeShareable) shareableChecked.add(value);
  subtreeShareable = enclosing && subtreeShareable;
  return bytes;
}

function checkInner(value: unknown, path: string, depth: number): Value {
  if (value === null) return null;
  if (value === commitTsPlaceholder) return commitTsPlaceholder;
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
  if (depth > MAX_NESTING_DEPTH) {
    throw new Error(`${path}: value nests deeper than the maximum ${MAX_NESTING_DEPTH} levels.`);
  }
  if (value instanceof ArrayBuffer) return markChecked(value.slice(0));
  if (ArrayBuffer.isView(value)) {
    return markChecked(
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
    const out = value.map((entry: unknown, index) => {
      if (entry === undefined) throw new Error(`undefined array element at ${path}[${index}]`);
      const checked = checkInner(entry, `${path}[${index}]`, depth + 1);
      pending ||= hasPendingCommitTs(checked);
      return checked;
    });
    return markPendingTree(markChecked(out), pending);
  }
  const object = plain(value);
  if (!object) throw new Error(`${path} must be a plain Convex object`);

  const out: Record<string, Value | undefined> = {};
  let pending = false;
  forEachObjectField(object, path, (key, v) => {
    const checked = v === undefined ? undefined : checkInner(v, `${path}.${key}`, depth + 1);
    pending ||= hasPendingCommitTs(checked);
    out[key] = checked;
  });
  return markPendingTree(markChecked(out), pending);
}

export function assertValueWalk(value: unknown, path: string): void {
  if (checked(value)) return;
  assertValueInner(value, true, path, 0);
}

function assertValueInner(value: unknown, topLevel: boolean, path: string, depth: number): void {
  if (value === undefined) {
    if (!topLevel) throw new Error(`${path} is undefined, which is not a valid Convex value`);
    return;
  }
  if (value === null) return;
  if (value === commitTsPlaceholder) return;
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
  const object = plain(value);
  if (!object) throw new Error(`${path} must be a plain Convex object`);
  forEachObjectField(object, path, (key, v) => {
    assertValueInner(v, false, `${path}.${key}`, depth + 1);
  });
}

function forEachObjectField(
  value: Record<string, unknown>,
  path: string,
  visit: (key: string, value: unknown) => void,
): void {
  let fields = 0;
  for (const [key, entry] of Object.entries(value)) {
    if (entry === undefined) continue;
    assertFieldName(key, path);
    if ((fields += 1) > MAX_OBJECT_FIELDS) {
      throw new Error(`${path}: object has more than the maximum ${MAX_OBJECT_FIELDS} fields.`);
    }
    visit(key, entry);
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
  if (Array.isArray(value)) {
    let pending = false;
    for (let i = 0; i < value.length; i += 1) {
      const revived = reviveValue(value[i]);
      pending ||= hasPendingCommitTs(revived);
      value[i] = revived;
    }
    return markPendingTree(value, pending);
  }
  const record = plain(value);
  if (record === undefined) return value;
  const keys = Object.keys(record);
  const [tag = ""] = keys;
  const tagged = record[tag];
  // Convex's tagged encodings carry a string (`$integer`, `$float`, `$bytes`) or `null`.
  if (keys.length === 1 && tag.startsWith("$") && (typeof tagged === "string" || tagged === null)) {
    return jsonToConvex({ [tag]: tagged });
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
  return markChecked(cloneTreeInner(value)) as T;
}

function cloneTreeInner(value: unknown): unknown {
  if (value === null || typeof value !== "object") return value;
  if (value === commitTsPlaceholder) return value;
  if (value instanceof ArrayBuffer) return markChecked(value.slice(0));
  if (Array.isArray(value)) {
    const out = value.map(cloneTreeInner);
    return markPendingTree(markChecked(out), value.some(hasPendingCommitTs));
  }
  const out: Record<string, unknown> = {};
  let pending = false;
  for (const [key, v] of Object.entries(value)) {
    const copied = cloneTreeInner(v);
    pending ||= hasPendingCommitTs(copied);
    out[key] = copied;
  }
  return markPendingTree(markChecked(out), pending);
}

export function checkObject(value: object): Record<string, Value | undefined> {
  const out = check(value);
  if (
    typeof out !== "object" ||
    out === null ||
    out instanceof CommitTsPlaceholder ||
    Array.isArray(out) ||
    out instanceof ArrayBuffer
  ) {
    throw new Error("expected a Convex object");
  }
  return out;
}

export function equals(a: unknown, b: unknown): boolean {
  return compare(a, b) === 0;
}

export function compare(a: unknown, b: unknown): number {
  const aPending = a === commitTsPlaceholder || pendingColumn(a) !== undefined;
  const bPending = b === commitTsPlaceholder || pendingColumn(b) !== undefined;
  const held = (value: unknown) => value as Value | undefined;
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
export function plain(value: unknown): Record<string, unknown> | undefined {
  const fields = record(value);
  if (fields === undefined) return undefined;
  const prototype: { constructor?: { name?: string } } | null = Object.getPrototypeOf(fields);
  return prototype === null ||
    prototype === Object.prototype ||
    prototype.constructor?.name === "Object"
    ? fields
    : undefined;
}
