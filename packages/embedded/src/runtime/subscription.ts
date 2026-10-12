import type { StoreBinding } from "../storage/binding";
import { Value } from "./value";
import { Pointer } from "../lib/pointer";
import { record } from "../lib/record";

import type { RemoteSubscription } from "../storage/types";
import { owner } from "./doc";
import { Cursor } from "../lib/cursor";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";

/**
 * The hosted subscription's arguments for a watch of `args`, each local id at `idPaths` and the
 * pagination cursor's boundary row mapped to their hosted ids, and the end the watch pinned its
 * paginated read at (`ends`): the range's end, or the boundary row it stands after. A cursor at
 * a page's provisional end starts where that page pinned its end (`starts`). `undefined`
 * while an id or cursor row they name has no hosted twin yet; a pinned end whose row has none is
 * left out until it does. `tables` names the table of every id it mapped or left as the device's,
 * since only a change to that table's rows can move one of them.
 */
export async function hostedPullArgs(
  store: StoreBinding,
  idPaths: readonly string[],
  args: Record<string, unknown>,
  ends: ReadonlyMap<string, string> = new Map(),
  starts: ReadonlyMap<string, string> = new Map(),
): Promise<
  | {
      subscription: Pick<RemoteSubscription, "args" | "cursor" | "end">;
      tables: ReadonlySet<string>;
    }
  | undefined
> {
  const encoded = Value.json(args);
  const tables = new Set<string>();
  for (const pointer of idPaths) {
    const localId = Pointer.read(encoded, pointer);
    if (typeof localId !== "string") {
      throw new EmbeddedInvariantError(`Validator-derived query ID path is missing: ${pointer}`);
    }
    const table = owner(localId);
    if (!table) continue;
    tables.add(table);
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
  const [pinned, ...others] = ends.values();
  if (others.length > 0) return undefined;
  const end = await hostedBoundary(store, Cursor.decode(pinned), tables);
  const bounded = end === null ? {} : { end: { boundary: end === "end" ? null : end } };
  const cursor = cursors[0];
  if (!cursor) return { subscription: { args: encoded, ...bounded }, tables };
  const { pin } = cursor.value;
  const anchored = pin === undefined ? undefined : starts.get(pin);
  const start = anchored === undefined ? cursor.value : Cursor.decode(anchored);
  const boundary = await hostedBoundary(store, start, tables);
  if (boundary === null || boundary === "end") return undefined;
  Pointer.write(encoded, cursor.path, null);
  return {
    subscription: { args: encoded, cursor: { path: cursor.path, boundary }, ...bounded },
    tables,
  };
}

type HostedBoundary = NonNullable<RemoteSubscription["cursor"]>["boundary"];

/**
 * The hosted boundary a device cursor stands after: its row and the index values it read there,
 * mapped to hosted ids, or `"end"` for the end of the range. `null` while the row has no hosted
 * twin, or for no cursor of ours.
 */
async function hostedBoundary(
  store: StoreBinding,
  cursor: Cursor | undefined,
  tables: Set<string>,
): Promise<HostedBoundary | "end" | null> {
  if (cursor === undefined) return null;
  const { position } = cursor;
  if (position === undefined) return "end";
  const rowId = position.at(-1)?.value;
  if (typeof rowId !== "string")
    throw new EmbeddedInvalidArgumentError("pagination cursor has no document boundary");
  const localBoundary = {
    rowId,
    values: position.map(({ field, value }) =>
      value === undefined
        ? { field, missing: true as const }
        : { field, value: Value.convexJson(value) },
    ),
  };
  const table = owner(localBoundary.rowId);
  if (!table)
    throw new EmbeddedInvalidArgumentError(
      "Local pagination cursor boundary is not an Embedded document ID.",
    );
  const mapping = await store.id.read(table, localBoundary.rowId);
  if (mapping?.mapping !== "mapped") return null;
  const boundaryValues = await Promise.all(
    localBoundary.values
      .filter((entry) => entry.field !== "_creationTime")
      .map(async (entry) => {
        if (!("value" in entry) || typeof entry.value !== "string") return entry;
        const valueTable = owner(entry.value);
        if (!valueTable) return entry;
        tables.add(valueTable);
        const valueMapping = await store.id.read(valueTable, entry.value);
        return valueMapping?.mapping === "mapped"
          ? { field: entry.field, value: valueMapping.convexId }
          : entry;
      }),
  );
  return {
    rowId: mapping.convexId,
    values: boundaryValues.map((value) =>
      value.field === "_id" ? { field: "_id", value: mapping.convexId } : value,
    ),
  };
}

function paginationCursors(value: unknown, path = ""): Array<{ path: string; value: Cursor }> {
  if (Array.isArray(value)) {
    return value.flatMap((entry, index) => paginationCursors(entry, `${path}/${index}`));
  }
  const fields = record(value);
  if (fields === undefined) return [];
  const cursor = Cursor.decode(fields.cursor);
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
