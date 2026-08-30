import { hashValue } from "../lib/hash";
import type { EmbeddedCrdtKind } from "../schema/meta";

const STALE_TEXT_BASE_ERROR_NAME = "ConvexEmbeddedStaleTextBaseError";

export function fieldValue(document: unknown, field: string): unknown {
  let cursor: unknown = document;
  for (const segment of field.split(".")) {
    if (typeof cursor !== "object" || cursor === null) return undefined;
    cursor = (cursor as Record<string, unknown>)[segment];
  }
  return cursor;
}

function isHighSurrogate(unit: number): boolean {
  return unit >= 0xd800 && unit <= 0xdbff;
}

function isLowSurrogate(unit: number): boolean {
  return unit >= 0xdc00 && unit <= 0xdfff;
}

/** A UTF-16 offset splits a surrogate pair when it lands between a high and its low unit. */
function splitsSurrogatePair(text: string, offset: number): boolean {
  return (
    offset > 0 &&
    offset < text.length &&
    isHighSurrogate(text.charCodeAt(offset - 1)) &&
    isLowSurrogate(text.charCodeAt(offset))
  );
}

export function hasUnpairedSurrogate(text: string): boolean {
  for (let i = 0; i < text.length; i += 1) {
    const unit = text.charCodeAt(i);
    if (isHighSurrogate(unit)) {
      if (!isLowSurrogate(text.charCodeAt(i + 1))) return true;
      i += 1;
    } else if (isLowSurrogate(unit)) {
      return true;
    }
  }
  return false;
}

export function assertIntentField(
  table: string,
  field: string,
  kind: EmbeddedCrdtKind,
  declared: EmbeddedCrdtKind | undefined,
): void {
  if (declared === undefined) throw new Error(`${table}.${field} is not an embedded ${kind} field`);
  if (declared !== kind) throw new Error(`${table}.${field} is embedded ${declared}, not ${kind}`);
}

export function assertFiniteDelta(table: string, field: string, delta: number): void {
  if (!Number.isFinite(delta)) {
    throw new Error(`count.add: ${table}.${field} delta must be a finite number`);
  }
}

/**
 * The value a field of each kind materializes while it holds no causal state. Every side derives
 * this from its own schema and none of them ships it over the wire, so it must agree with the
 * Rust `crdt_doc_value` of a fresh `LoroDoc`, which `tests/unit/verifier.ts` pins.
 */
export function emptyCrdtValue(kind: EmbeddedCrdtKind): unknown {
  switch (kind) {
    case "text":
      return "";
    case "count":
      return 0;
    case "set":
      return [];
    case "loro":
      return {};
  }
}

/**
 * Fill in the empty value of every required collaborative field the materializer returned nothing
 * for. `values` carries only fields that hold causal state, and a required field that holds none
 * still has a value the application declared it always has.
 */
export function withEmptyCrdtValues(
  required: ReadonlyMap<string, EmbeddedCrdtKind> | undefined,
  values: Record<string, unknown>,
): Record<string, unknown> {
  if (required === undefined || required.size === 0) return values;
  let filled = values;
  for (const [field, kind] of required) {
    if (filled[field] !== undefined) continue;
    if (filled === values) filled = { ...values };
    filled[field] = emptyCrdtValue(kind);
  }
  return filled;
}

export type CountAddDecision = { consume: false } | { consume: true; next: number };

export function validateCountAdd(
  table: string,
  id: string,
  field: string,
  document: Record<string, unknown> | null,
  delta: number,
): CountAddDecision {
  assertFiniteDelta(table, field, delta);
  if (!document) throw new Error(`count.add: document not found: ${id}`);
  const currentValue = fieldValue(document, field);
  if (currentValue !== undefined && typeof currentValue !== "number") {
    throw new Error(`count.add: ${table}.${field} is not a number`);
  }
  if (delta === 0) return { consume: false };
  const next = (currentValue ?? 0) + delta;
  if (!Number.isFinite(next)) {
    throw new Error(`count.add: ${table}.${field} result must be a finite number`);
  }
  return { consume: true, next };
}

export function validateSetField(
  operation: "set.add" | "set.delete",
  table: string,
  id: string,
  field: string,
  document: Record<string, unknown> | null,
): unknown[] {
  if (!document) throw new Error(`${operation}: document not found: ${id}`);
  const currentValue = fieldValue(document, field);
  if (currentValue !== undefined && !Array.isArray(currentValue)) {
    throw new Error(`${operation}: ${table}.${field} is not an array`);
  }
  return (currentValue as unknown[] | undefined) ?? [];
}

export function validateTextSplice(
  table: string,
  id: string,
  field: string,
  document: Record<string, unknown> | null,
  change: { delete: number; index: number; insert: string },
): string {
  if (!document) throw new Error(`text.splice: document not found: ${id}`);
  const currentValue = fieldValue(document, field);
  if (currentValue !== undefined && typeof currentValue !== "string") {
    throw new Error(`text.splice: ${table}.${field} is not a string`);
  }
  const source = (currentValue as string | undefined) ?? "";
  const end = change.index + change.delete;
  if (
    change.index < 0 ||
    change.delete < 0 ||
    change.index > source.length ||
    end > source.length
  ) {
    throw new Error("text.splice: change range is outside the current value");
  }
  if (splitsSurrogatePair(source, change.index) || splitsSurrogatePair(source, end)) {
    throw new Error("text.splice: change range must start and end on a Unicode scalar boundary");
  }
  if (hasUnpairedSurrogate(change.insert)) {
    throw new Error("text.splice: insert is not valid Unicode (contains an unpaired surrogate)");
  }
  return source;
}

/**
 * The positional intent one validated `text.splice` denotes. The app expresses `index` and `delete`
 * in the UTF-16 units of its own string; the causal engine addresses text by Unicode scalar. Both
 * the authoring runtime and the hosted replay derive the intent through here against the same
 * source text, so the replay authorizes the very intent the client carried.
 */
export function textSpliceIntent(
  source: string,
  change: { delete: number; index: number; insert: string },
): { delete: number; index: number; insert: string } {
  const end = change.index + change.delete;
  return {
    delete: codePointLength(source.slice(change.index, end)),
    index: codePointLength(source.slice(0, change.index)),
    insert: change.insert,
  };
}

/** Count Unicode scalars in a boundary-aligned substring, the position unit the causal engine expects. */
function codePointLength(text: string): number {
  let count = 0;
  for (let i = 0; i < text.length; i += 1) {
    if (isHighSurrogate(text.charCodeAt(i)) && isLowSurrogate(text.charCodeAt(i + 1))) i += 1;
    count += 1;
  }
  return count;
}

/** A positional {@link validateTextSplice} was computed against a value that has since changed. */
export class StaleTextBaseError extends Error {
  constructor(message: string) {
    super(message);
    this.name = STALE_TEXT_BASE_ERROR_NAME;
  }
}

/**
 * Whole-base precondition for a positional splice. `base` is the {@link hashValue} fingerprint of the
 * entire pre-splice value the edit was computed against; an undefined `base` is the raw-primitive
 * escape hatch that opts a caller out of the check.
 */
export async function assertTextBase(
  table: string,
  field: string,
  source: string,
  base: string | undefined,
): Promise<void> {
  if (base === undefined) return;
  if ((await hashValue(source)) !== base) {
    throw new StaleTextBaseError(
      `text.splice: ${table}.${field} changed since this edit was computed; rebase and retry`,
    );
  }
}

/** True when `error` is a {@link StaleTextBaseError}, including one rehydrated across the wire. */
export function isStaleTextBaseError(error: unknown): boolean {
  return (
    error instanceof StaleTextBaseError ||
    (typeof error === "object" &&
      error !== null &&
      (error as { name?: unknown }).name === STALE_TEXT_BASE_ERROR_NAME)
  );
}

/** True when `error` is the out-of-range failure {@link validateTextSplice} raises for a moved value. */
export function isSpliceRangeError(error: unknown): boolean {
  return (
    error instanceof Error && error.message.includes("change range is outside the current value")
  );
}
