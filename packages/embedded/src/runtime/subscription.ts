import { Value } from "./value";
import { Pointer } from "../lib/pointer";
import { record } from "../lib/record";

import type { RemoteSubscription, RuntimeStorageWriter } from "../storage/types";
import { owner } from "./doc";
import { PageCursor } from "./query";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";

export async function hostedPullArgs(
  store: RuntimeStorageWriter,
  idPaths: readonly string[],
  args: Record<string, unknown>,
): Promise<Pick<RemoteSubscription, "args" | "cursor"> | undefined> {
  const encoded = Value.json(args);
  for (const pointer of idPaths) {
    const localId = Pointer.read(encoded, pointer);
    if (typeof localId !== "string") {
      throw new EmbeddedInvariantError(`Validator-derived query ID path is missing: ${pointer}`);
    }
    const table = owner(localId);
    if (!table) continue;
    const mapping = await store.id.read(table, localId);
    if (mapping?.mapping === "mapped") Pointer.write(encoded, pointer, mapping.convexId);
    else if (mapping?.mapping === "deleted" && mapping.convexId !== undefined) {
      Pointer.write(encoded, pointer, mapping.convexId);
    } else return undefined;
  }
  const cursors = paginationCursors(args);
  if (cursors.length > 1) {
    throw new EmbeddedInvalidArgumentError(
      "A local-capable query may contain at most one pagination cursor.",
    );
  }
  const cursor = cursors[0];
  if (!cursor) return { args: encoded };
  const localBoundary = PageCursor.decode(cursor.value)?.boundary;
  if (localBoundary === undefined) return undefined;
  const table = owner(localBoundary.rowId);
  if (!table)
    throw new EmbeddedInvalidArgumentError(
      "Local pagination cursor boundary is not an Embedded document ID.",
    );
  const mapping = await store.id.read(table, localBoundary.rowId);
  if (mapping?.mapping !== "mapped") return undefined;
  const boundaryValues = await Promise.all(
    localBoundary.values
      .filter((entry) => entry.field !== "_creationTime")
      .map(async (entry) => {
        if (!("value" in entry) || typeof entry.value !== "string") return entry;
        const valueTable = owner(entry.value);
        if (!valueTable) return entry;
        const valueMapping = await store.id.read(valueTable, entry.value);
        return valueMapping?.mapping === "mapped"
          ? { field: entry.field, value: valueMapping.convexId }
          : entry;
      }),
  );
  Pointer.write(encoded, cursor.path, null);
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
  const fields = record(value);
  if (fields === undefined) return [];
  const cursor = PageCursor.decode(fields.cursor)?.text;
  const found =
    cursor !== undefined && typeof fields.numItems === "number"
      ? [{ path: `${path}/cursor`, value: cursor }]
      : [];
  return [
    ...found,
    ...Object.entries(fields).flatMap(([key, entry]) =>
      paginationCursors(entry, `${path}/${key.replaceAll("~", "~0").replaceAll("/", "~1")}`),
    ),
  ];
}
