import type { PaginationOptions, PaginationResult } from "convex/server";

import type { Id } from "../convex/_generated/dataModel.ts";
import { OPTIMISTIC } from "./laid.ts";
import type { Row } from "./opener.ts";
import { Pages } from "./pages.ts";

type BlockId = Id<"blocks">;

/** A block where the list shows it: its id and the block it sits under. */
export type Placed = { readonly id: BlockId; readonly parent: BlockId | null };

/** One level as loaded: its blocks in their order, and whether every page of it has loaded. */
type Level = { readonly ids: readonly BlockId[]; readonly done: boolean };

const unloaded: Level = { ids: [], done: false };

/**
 * A page's outline as its levels have loaded: the body's blocks and each block's children, each
 * level `pages:blocks` read a page at a time in its order.
 */
export class Outline {
  constructor(readonly levels: ReadonlyMap<BlockId | null, Level>) {}

  get order(): readonly BlockId[] {
    return this.level(null).ids;
  }

  /** The level under `parent`, the body's when null; one still to load holds nothing yet. */
  level(parent: BlockId | null): Level {
    return this.levels.get(parent) ?? unloaded;
  }

  children(id: BlockId): readonly BlockId[] {
    return this.level(id).ids;
  }

  /** The order `parent` holds, the body's when null. */
  siblings(parent: BlockId | null): readonly BlockId[] {
    return this.level(parent).ids;
  }
}

/** Where a page's levels stand, as `Pages` names a list's. */
type LevelsSnapshot =
  | {
      readonly kind: "read";
      readonly outline: Outline;
      readonly pages: readonly (readonly Row[])[];
      /** Every page of every level has loaded. */
      readonly whole: boolean;
    }
  | { readonly kind: "asked" }
  | { readonly kind: "failed"; readonly error: unknown };

function sameIds(left: readonly BlockId[], right: readonly BlockId[]): boolean {
  return left.length === right.length && left.every((id, at) => id === right[at]);
}

/**
 * A page's body read a level at a time: the top level, and the level under each block whose
 * `nested` is set once its row is read, each grown page by page as `usePaginatedQuery` grows one.
 * The outline is the same object while no level's blocks moved, so a keystroke leaves it.
 */
export class Levels {
  readonly #levels = new Map<BlockId | null, Pages<Row>>();
  readonly #stops = new Map<BlockId | null, () => void>();
  #outline: Outline | undefined;

  constructor(
    private readonly open: (
      parent: BlockId | null,
      paginationOpts: PaginationOptions,
    ) => {
      onUpdate(callback: () => void): () => void;
      localQueryResult(): PaginationResult<Row> | undefined;
    },
    private readonly numItems: number,
    private readonly changed: () => void,
  ) {}

  /** Starts reading the top level. */
  start(): void {
    this.#follow(null);
  }

  /** Asks for the next page of every level that can load more: whether any was asked for. */
  loadMore(): boolean {
    let asked = false;
    for (const pages of this.#levels.values())
      while (pages.snapshot.status === "CanLoadMore" && pages.loadMore()) asked = true;
    return asked;
  }

  /**
   * Opens the level under each read block whose `nested` is set, and closes each level whose block
   * no longer has one: a block still under its optimistic id has no level to read yet.
   */
  follow(): void {
    const wanted = new Set<BlockId | null>([null]);
    for (const pages of this.#levels.values())
      for (const page of pages.snapshot.pages)
        for (const row of page)
          if (row.nested === true && !row._id.startsWith(OPTIMISTIC)) wanted.add(row._id);
    for (const parent of this.#levels.keys())
      if (!wanted.has(parent)) {
        this.#stops.get(parent)?.();
        this.#stops.delete(parent);
        this.#levels.get(parent)?.close();
        this.#levels.delete(parent);
      }
    for (const parent of wanted) if (!this.#levels.has(parent)) this.#follow(parent);
  }

  get snapshot(): LevelsSnapshot {
    const top = this.#levels.get(null)?.snapshot;
    if (top === undefined || top.status === "LoadingFirstPage") return { kind: "asked" };
    const read = new Map<BlockId | null, Level>();
    const pages: (readonly Row[])[] = [];
    let whole = true;
    for (const [parent, level] of this.#levels) {
      const snapshot = level.snapshot;
      if (snapshot.status === "Failed") return { kind: "failed", error: snapshot.error };
      const done = snapshot.status === "Exhausted";
      whole &&= done;
      pages.push(...snapshot.pages);
      read.set(parent, { ids: snapshot.pages.flat().map((row) => row._id), done });
    }
    const was = this.#outline;
    const moved =
      was === undefined ||
      was.levels.size !== read.size ||
      [...read].some(([parent, level]) => {
        const before = was.levels.get(parent);
        return before?.done !== level.done || !sameIds(before.ids, level.ids);
      });
    if (moved) this.#outline = new Outline(read);
    return { kind: "read", outline: this.#outline ?? new Outline(read), pages, whole };
  }

  close(): void {
    for (const stop of this.#stops.values()) stop();
    this.#stops.clear();
    for (const pages of this.#levels.values()) pages.close();
    this.#levels.clear();
  }

  #follow(parent: BlockId | null): void {
    const pages = new Pages<Row>(
      (paginationOpts) => this.open(parent, paginationOpts),
      this.numItems,
    );
    this.#levels.set(parent, pages);
    this.#stops.set(parent, pages.subscribe(this.changed));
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
