import type { PaginationOptions, PaginationResult } from "convex/server";

/** What a paginated query's watch answers, as the embedded client's `watch` returns it. */
export interface PageWatch<Item> {
  onUpdate(callback: () => void): () => void;
  localQueryResult(): PaginationResult<Item> | undefined;
}

/** Where the list stands, named as Convex's `usePaginatedQuery` names it. */
export type PagesStatus = "LoadingFirstPage" | "CanLoadMore" | "LoadingMore" | "Exhausted";

export interface PagesSnapshot<Item> {
  readonly results: readonly Item[];
  readonly status: PagesStatus;
  readonly error: unknown;
}

type Bounds = Pick<PaginationOptions, "cursor" | "endCursor">;

/** One page's watch and the latest result it answered. */
class Page<Item> {
  result: PaginationResult<Item> | undefined;
  error: unknown;
  readonly #stop: () => void;

  constructor(
    readonly bounds: Bounds,
    watch: PageWatch<Item>,
    changed: () => void,
  ) {
    const read = (): void => {
      try {
        const result = watch.localQueryResult();
        if (result === undefined || result === this.result) return;
        this.result = result;
        this.error = undefined;
      } catch (error) {
        this.error = error;
      }
      changed();
    };
    this.#stop = watch.onUpdate(read);
    read();
  }

  close(): void {
    this.#stop();
  }
}

/**
 * A paginated query read as a growing list of pages, the way Convex's `usePaginatedQuery` reads
 * one: the first page from the start, and each later page from the cursor the page before it
 * continued at.
 *
 * Each page runs on the device, which keeps no query journal, so a page asked for `numItems` rows
 * answers `numItems` rows at every re-run: a row inserted above its end pushes its last row out,
 * past the cursor the next page starts after, and that row would show on neither page. Loading
 * the next page therefore pins the one before it to end where it ended (`endCursor`), as Convex
 * pins a page it splits; a pinned page grows with the rows written into it and loses none.
 */
export class Pages<Item> {
  #pages: Page<Item>[] = [];
  /** The page each pinned one replaces, shown until its pin answers. */
  #unpinned = new Map<Page<Item>, Page<Item>>();
  #listeners = new Set<() => void>();
  #snapshot: PagesSnapshot<Item> = { results: [], status: "LoadingFirstPage", error: undefined };

  constructor(
    private readonly open: (paginationOpts: PaginationOptions) => PageWatch<Item>,
    private readonly numItems: number,
    private readonly key: (item: Item) => string,
  ) {}

  get snapshot(): PagesSnapshot<Item> {
    return this.#snapshot;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    if (this.#pages.length === 0) {
      this.#pages.push(this.#page({ cursor: null }));
      this.#changed();
    }
    return () => {
      this.#listeners.delete(listener);
      if (this.#listeners.size === 0) this.close();
    };
  };

  /** Asks for the page after the last one; `false` while that one has not answered or none is left. */
  readonly loadMore = (): boolean => {
    const last = this.#pages.at(-1);
    const result = last === undefined ? undefined : this.#result(last);
    if (last === undefined || result === undefined || result.isDone) return false;
    const pinned = this.#page({ cursor: last.bounds.cursor, endCursor: result.continueCursor });
    this.#unpinned.set(pinned, last);
    this.#pages.splice(-1, 1, pinned, this.#page({ cursor: result.continueCursor }));
    this.#changed();
    return true;
  };

  close(): void {
    for (const page of [...this.#pages, ...this.#unpinned.values()]) page.close();
    this.#pages = [];
    this.#unpinned.clear();
  }

  #page(bounds: Bounds): Page<Item> {
    return new Page(bounds, this.open({ ...bounds, numItems: this.numItems }), () =>
      this.#changed(),
    );
  }

  #result(page: Page<Item>): PaginationResult<Item> | undefined {
    return page.result ?? this.#unpinned.get(page)?.result;
  }

  #changed(): void {
    for (const [pinned, unpinned] of this.#unpinned) {
      if (pinned.result === undefined && pinned.error === undefined) continue;
      unpinned.close();
      this.#unpinned.delete(pinned);
    }
    const seen = new Set<string>();
    const results: Item[] = [];
    let error: unknown;
    for (const page of this.#pages) {
      error ??= page.error;
      for (const item of this.#result(page)?.page ?? []) {
        const key = this.key(item);
        if (seen.has(key)) continue;
        seen.add(key);
        results.push(item);
      }
    }
    const [firstPage] = this.#pages;
    const lastPage = this.#pages.at(-1);
    const first = firstPage === undefined ? undefined : this.#result(firstPage);
    const last = lastPage === undefined ? undefined : this.#result(lastPage);
    const status: PagesStatus =
      first === undefined
        ? "LoadingFirstPage"
        : last === undefined
          ? "LoadingMore"
          : last.isDone
            ? "Exhausted"
            : "CanLoadMore";
    this.#snapshot = { results, status, error };
    for (const listener of this.#listeners) listener();
  }
}
