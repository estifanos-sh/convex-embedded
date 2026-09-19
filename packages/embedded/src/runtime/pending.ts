import { CommitTsPlaceholder, jsonToConvex } from "convex/values";

// Convex decodes every `$commitTs` to one shared instance; identity comparisons rely on that.
const placeholder = jsonToConvex({ $commitTs: null });
if (!(placeholder instanceof CommitTsPlaceholder)) {
  throw new Error("convex/values did not decode $commitTs to its placeholder");
}
export const commitTsPlaceholder: CommitTsPlaceholder = placeholder;

const pendingTrees = new WeakSet<object>();
const MAX_INT64 = (1n << 63n) - 1n;

export function markPendingTree<T>(value: T, pending: boolean): T {
  if (pending && typeof value === "object" && value !== null) pendingTrees.add(value);
  return value;
}

export function hasPendingCommitTs(value: unknown): boolean {
  return (
    value === commitTsPlaceholder ||
    (typeof value === "object" && value !== null && pendingTrees.has(value))
  );
}

/** @internal */
export function projectPendingCommitTs(value: unknown): unknown {
  return value === commitTsPlaceholder ? MAX_INT64 : value;
}

export function assertNoPendingCommitTs(value: unknown, surface: string): void {
  if (!hasPendingCommitTs(value)) return;
  throw new Error(`${surface} cannot contain db.vars.commitTs outside a mutation write.`);
}

export function pendingCommitTsRead(
  value: Record<string, unknown>,
  timestamp: bigint,
): Record<string, unknown>;
export function pendingCommitTsRead(value: unknown, timestamp: bigint): unknown;
export function pendingCommitTsRead(value: unknown, timestamp: bigint): unknown {
  if (!hasPendingCommitTs(value)) return value;
  return resolve(value, timestamp);
}

export function knownPendingCommitTsRead(
  value: Record<string, unknown>,
  timestamp: bigint,
): Record<string, unknown>;
export function knownPendingCommitTsRead(value: unknown, timestamp: bigint): unknown;
export function knownPendingCommitTsRead(value: unknown, timestamp: bigint): unknown {
  return resolveKnown(value, timestamp);
}

function resolve(value: unknown, timestamp: bigint): unknown {
  if (value === commitTsPlaceholder) return timestamp;
  if (!hasPendingCommitTs(value)) return value;
  if (Array.isArray(value)) return value.map((entry) => resolve(entry, timestamp));
  if (value !== null && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(value)) out[key] = resolve(entry, timestamp);
    return out;
  }
  return value;
}

function resolveKnown(value: unknown, timestamp: bigint): unknown {
  if (value === commitTsPlaceholder) return timestamp;
  if (Array.isArray(value)) return value.map((entry) => resolveKnown(entry, timestamp));
  if (value !== null && typeof value === "object") {
    const prototype = Object.getPrototypeOf(value);
    if (prototype !== Object.prototype && prototype !== null) return value;
    const out: Record<string, unknown> = {};
    for (const [key, entry] of Object.entries(value)) out[key] = resolveKnown(entry, timestamp);
    return out;
  }
  return value;
}
