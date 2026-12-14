import type { FunctionReturnType } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";

type BlockId = Id<"blocks">;
type OrderRow = FunctionReturnType<typeof api.pages.outline>[number];

/** A block where the list shows it: its id and the block it sits under. */
export type Placed = { readonly id: BlockId; readonly parent: BlockId | null };

/** A page's outline as `pages:outline` answers it: the body's order and each block's children. */
export class Outline {
  readonly order: readonly BlockId[];
  readonly #children = new Map<BlockId, readonly BlockId[]>();

  /** @param rows The answer read, the same array while nothing in the outline moved. */
  constructor(readonly rows: readonly OrderRow[]) {
    let order: readonly BlockId[] = [];
    for (const row of rows)
      if (row.parent === undefined) order = row.blocks;
      else this.#children.set(row.parent, row.blocks);
    this.order = order;
  }

  children(id: BlockId): readonly BlockId[] {
    return this.#children.get(id) ?? [];
  }

  /** The order `parent` holds, the body's when null. */
  siblings(parent: BlockId | null): readonly BlockId[] {
    return parent === null ? this.order : this.children(parent);
  }
}

/**
 * Where a block dropped at `gap` of `rest` (the list without it and what is under it) goes: the
 * first child of the block above the gap when that block's children follow it, else after it
 * beside it, or first with nothing above; as the Swift and Kotlin editors place a drop.
 */
export function dropped(
  rest: readonly Placed[],
  gap: number,
): { parent: BlockId | null; after: BlockId | null } {
  const above = rest[gap - 1];
  const first = above !== undefined && rest[gap]?.parent === above.id;
  return {
    parent: first ? above.id : (above?.parent ?? null),
    after: first ? null : (above?.id ?? null),
  };
}

/** The `selected` blocks in the list's order, each without those under a selected block. */
export function chosen(entries: readonly Placed[], selected: ReadonlySet<BlockId>): BlockId[] {
  const parents = new Map(entries.map((entry) => [entry.id, entry.parent]));
  return entries
    .filter((entry) => {
      if (!selected.has(entry.id)) return false;
      for (let at = entry.parent; at !== null; at = parents.get(at) ?? null)
        if (selected.has(at)) return false;
      return true;
    })
    .map((entry) => entry.id);
}
