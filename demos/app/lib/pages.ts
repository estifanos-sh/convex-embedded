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

/** One page's watch and the latest result it answered. */
class Page<Item> {
  result: PaginationResult<Item> | undefined;
  error: unknown;
  readonly #stop: () => void;

  constructor(watch: PageWatch<Item>, changed: () => void) {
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
 * continued at. Each page's watch keeps the end its first answer fixed, so a row written into a
 * page grows that page and no row falls between two of them.
 */
export class Pages<Item> {
  #pages: Page<Item>[] = [];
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
      this.#pages.push(this.#page(null));
      this.#changed();
    }
    return () => {
      this.#listeners.delete(listener);
      if (this.#listeners.size === 0) this.close();
    };
  };

  /** Asks for the page after the last one; `false` while that one has not answered or none is left. */
  readonly loadMore = (): boolean => {
    const result = this.#pages.at(-1)?.result;
    if (result === undefined || result.isDone) return false;
    this.#pages.push(this.#page(result.continueCursor));
    this.#changed();
    return true;
  };

  close(): void {
    for (const page of this.#pages) page.close();
    this.#pages = [];
  }

  #page(cursor: string | null): Page<Item> {
    return new Page(this.open({ cursor, numItems: this.numItems }), () => this.#changed());
  }

  #changed(): void {
    const seen = new Set<string>();
    const results: Item[] = [];
    let error: unknown;
    // As Convex's `usePaginatedQuery`: the pages in order up to the first still loading.
    let loading = false;
    for (const page of this.#pages) {
      error ??= page.error;
      if (page.result === undefined) {
        loading = true;
        break;
      }
      for (const item of page.result.page) {
        const key = this.key(item);
        if (seen.has(key)) continue;
        seen.add(key);
        results.push(item);
      }
    }
    const first = this.#pages[0]?.result;
    const last = this.#pages.at(-1)?.result;
    const status: PagesStatus =
      first === undefined
        ? "LoadingFirstPage"
        : loading || last === undefined
          ? "LoadingMore"
          : last.isDone
            ? "Exhausted"
            : "CanLoadMore";
    this.#snapshot = { results, status, error };
    for (const listener of this.#listeners) listener();
  }
}
