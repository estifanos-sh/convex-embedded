import { CommitTsPlaceholder, jsonToConvex } from "convex/values";
import type { JSONValue } from "convex/values";

export const commitTsPlaceholder = jsonToConvex({
  $commitTs: null,
} as JSONValue) as CommitTsPlaceholder;

const pendingTrees = new WeakSet<object>();
const MAX_INT64 = (1n << 63n) - 1n;

export function isPendingCommitTs(value: unknown): value is CommitTsPlaceholder {
  return value === commitTsPlaceholder;
}

export function markPendingTree<T>(value: T, pending: boolean): T {
  if (pending && typeof value === "object" && value !== null) pendingTrees.add(value);
  return value;
}

export function hasPendingCommitTs(value: unknown): boolean {
  return (
    isPendingCommitTs(value) ||
    (typeof value === "object" && value !== null && pendingTrees.has(value))
  );
}

/** @internal */
export function projectPendingCommitTs(value: unknown): unknown {
  return isPendingCommitTs(value) ? MAX_INT64 : value;
}

export function assertNoPendingCommitTs(value: unknown, surface: string): void {
  if (!hasPendingCommitTs(value)) return;
  throw new Error(`${surface} cannot contain db.vars.commitTs outside a mutation write.`);
}

export function pendingCommitTsRead<T>(value: T, timestamp: bigint): T {
  if (!hasPendingCommitTs(value)) return value;
  return resolve(value, timestamp) as T;
}

export function knownPendingCommitTsRead<T>(value: T, timestamp: bigint): T {
  return resolveKnown(value, timestamp) as T;
}

function resolve(value: unknown, timestamp: bigint): unknown {
  if (isPendingCommitTs(value)) return timestamp;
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
  if (isPendingCommitTs(value)) return timestamp;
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
