/**
 * The hosted subscription one watched query stands for.
 *
 * @remarks
 * A watch names its query in local currency; the deployment re-runs the same `fn(args)` in wire
 * currency (`law:id-currency`). This module is that translation and nothing else — the argument
 * seam's id substitution, the one pagination cursor a local-capable query may carry, and the
 * ordering that makes a published scope a set rather than a sequence.
 *
 * @internal
 */
import { convexToJson, type JSONValue, type Value } from "convex/values";

import { canonicalJson } from "../lib/hash";
import type { RemoteSubscription, RuntimeStorageWriter } from "../storage/types";
import { tableFromId } from "./doc";
import { pageCursorBoundary } from "./query";

export async function hostedPullArgs(
  store: RuntimeStorageWriter,
  idPaths: readonly string[],
  args: Record<string, unknown>,
): Promise<Pick<RemoteSubscription, "args" | "cursor"> | undefined> {
  const encoded = convexToJson(args as Value);
  for (const pointer of idPaths) {
    const slot = jsonPointerSlot(encoded, pointer);
    if (!slot || typeof slot.value !== "string") {
      throw new Error(`Validator-derived query ID path is missing: ${pointer}`);
    }
    const localId = slot.value;
    const table = tableFromId(localId);
    if (!table) continue;
    const mapping = await store.id.read(table, localId);
    if (mapping?.mapping === "mapped") slot.write(mapping.convexId);
    else if (mapping?.mapping === "deleted" && mapping.convexId !== undefined) {
      slot.write(mapping.convexId);
    } else return undefined;
  }
  const cursors = paginationCursors(args);
  if (cursors.length > 1) {
    throw new Error("A local-capable query may contain at most one pagination cursor.");
  }
  const cursor = cursors[0];
  if (!cursor) return { args: encoded };
  const localBoundary = pageCursorBoundary(cursor.value);
  if (localBoundary === undefined) return undefined;
  const table = tableFromId(localBoundary.rowId);
  if (!table) throw new Error("Local pagination cursor boundary is not an Embedded document ID.");
  const mapping = await store.id.read(table, localBoundary.rowId);
  if (mapping?.mapping !== "mapped") return undefined;
  const boundaryValues = await Promise.all(
    localBoundary.values
      // Offline and hosted inserts necessarily have different Convex creation times. The hosted
      // row id locates the exact boundary row; user-controlled index fields still guard against
      // resolving a cursor after that row has moved.
      .filter((entry) => entry.field !== "_creationTime")
      .map(async (entry) => {
        if (!("value" in entry) || typeof entry.value !== "string") return entry;
        const valueTable = tableFromId(entry.value);
        if (!valueTable) return entry;
        const valueMapping = await store.id.read(valueTable, entry.value);
        return valueMapping?.mapping === "mapped"
          ? { field: entry.field, value: valueMapping.convexId }
          : entry;
      }),
  );
  const slot = jsonPointerSlot(encoded, cursor.path);
  if (!slot) throw new Error("Pagination cursor path is missing from encoded query arguments.");
  slot.write(null);
  return {
    args: encoded,
    cursor: {
      path: cursor.path,
      boundary: {
        rowId: mapping.convexId,
        values: boundaryValues.map((value) =>
          value.field === "_id" ? { field: "_id", value: mapping.convexId } : value,
        ),
      },
    },
  };
}

function paginationCursors(value: unknown, path = ""): Array<{ path: string; value: string }> {
  if (Array.isArray(value)) {
    return value.flatMap((entry, index) => paginationCursors(entry, `${path}/${index}`));
  }
  if (value === null || typeof value !== "object") return [];
  const record = value as Record<string, unknown>;
  const found =
    typeof record.cursor === "string" &&
    record.cursor.startsWith("v1:") &&
    typeof record.numItems === "number"
      ? [{ path: `${path}/cursor`, value: record.cursor }]
      : [];
  return [
    ...found,
    ...Object.entries(record).flatMap(([key, entry]) =>
      paginationCursors(entry, `${path}/${key.replaceAll("~", "~0").replaceAll("/", "~1")}`),
    ),
  ];
}

export function jsonPointerSlot(
  value: unknown,
  pointer: string,
): { value: unknown; write(value: unknown): void } | undefined {
  const parts = pointer
    .split("/")
    .slice(1)
    .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
  if (parts.length === 0) return undefined;
  let parent = value;
  for (const part of parts.slice(0, -1)) {
    if (Array.isArray(parent)) parent = parent[Number(part)];
    else if (parent !== null && typeof parent === "object") {
      parent = (parent as Record<string, unknown>)[part];
    } else return undefined;
  }
  const last = parts.at(-1)!;
  if (Array.isArray(parent)) {
    const index = Number(last);
    return { value: parent[index], write: (value) => (parent[index] = value) };
  }
  if (parent === null || typeof parent !== "object") return undefined;
  const record = parent as Record<string, unknown>;
  return { value: record[last], write: (value) => (record[last] = value) };
}

export function compareSubscription(
  left: { fn: string; args: JSONValue },
  right: { fn: string; args: JSONValue },
): number {
  const leftKey = canonicalJson(left);
  const rightKey = canonicalJson(right);
  return leftKey < rightKey ? -1 : leftKey > rightKey ? 1 : 0;
}
