import type { PaginationOptions, PaginationResult } from "convex/server";

/** What a paginated query's watch answers, as the client's `watchQuery` returns it. */
interface PageWatch<Item> {
  onUpdate(callback: () => void): () => void;
  localQueryResult(): PaginationResult<Item> | undefined;
}

/** Where the list stands, named as Convex's `usePaginatedQuery` names it. */
type PagesStatus = "LoadingFirstPage" | "CanLoadMore" | "LoadingMore" | "Exhausted";

/**
 * The loaded pages in order, up to the first still loading: an unchanged page is the same array
 * from one snapshot to the next, so a reader touches only the pages that moved.
 */
type PagesSnapshot<Item> =
  | { readonly pages: readonly (readonly Item[])[]; readonly status: PagesStatus }
  | {
      readonly pages: readonly (readonly Item[])[];
      readonly status: "Failed";
      readonly error: unknown;
    };

type PageState<Item> =
  | { readonly kind: "asked" }
  | { readonly kind: "answered"; readonly result: PaginationResult<Item> }
  | { readonly kind: "failed"; readonly error: unknown };

/** One page's watch and the latest answer it gave. */
class Page<Item> {
  state: PageState<Item> = { kind: "asked" };
  readonly #stop: () => void;

  get result(): PaginationResult<Item> | undefined {
    return this.state.kind === "answered" ? this.state.result : undefined;
  }

  constructor(watch: PageWatch<Item>, changed: () => void) {
    const read = (): void => {
      try {
        const result = watch.localQueryResult();
        if (result === undefined || result === this.result) return;
        this.state = { kind: "answered", result };
      } catch (error) {
        this.state = { kind: "failed", error };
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
 * A paginated query read outside React as a growing list of pages, the way Convex's
 * `usePaginatedQuery` reads one: the first page from the start, and each later page from the cursor the page before it
 * continued at. Each page's watch keeps the end its first answer fixed, so a row written into a
 * page grows that page and no row falls between two of them.
 */
export class Pages<Item> {
  #pages: Page<Item>[] = [];
  #listeners = new Set<() => void>();
  #snapshot: PagesSnapshot<Item> = { pages: [], status: "LoadingFirstPage" };

  constructor(
    private readonly open: (paginationOpts: PaginationOptions) => PageWatch<Item>,
    private readonly numItems: number,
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
    const pages: (readonly Item[])[] = [];
    // As Convex's `usePaginatedQuery`: the pages in order up to the first still loading.
    let loading = false;
    for (const page of this.#pages) {
      const state = page.state;
      if (state.kind === "failed") {
        this.#snapshot = { pages, status: "Failed", error: state.error };
        for (const listener of this.#listeners) listener();
        return;
      }
      if (state.kind === "asked") {
        loading = true;
        break;
      }
      pages.push(state.result.page);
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
    this.#snapshot = { pages, status };
    for (const listener of this.#listeners) listener();
  }
}
