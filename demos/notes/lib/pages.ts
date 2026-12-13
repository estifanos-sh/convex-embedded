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

function samePages<Item>(
  left: readonly (readonly Item[])[],
  right: readonly (readonly Item[])[],
): boolean {
  return left.length === right.length && left.every((page, at) => page === right[at]);
}

/** One page's watch, read live from the client's staged transition snapshot. */
class Page<Item> {
  readonly #stop: () => void;

  constructor(
    private readonly watch: PageWatch<Item>,
    changed: () => void,
  ) {
    this.#stop = watch.onUpdate(changed);
  }

  read(): PageState<Item> {
    try {
      const result = this.watch.localQueryResult();
      return result === undefined ? { kind: "asked" } : { kind: "answered", result };
    } catch (error) {
      return { kind: "failed", error };
    }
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
  #told: PagesSnapshot<Item> = this.#snapshot;

  constructor(
    private readonly open: (paginationOpts: PaginationOptions) => PageWatch<Item>,
    private readonly numItems: number,
  ) {}

  get snapshot(): PagesSnapshot<Item> {
    this.#sync();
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
    let last: PaginationResult<Item> | undefined;
    for (const page of this.#pages) {
      const state = page.read();
      if (state.kind !== "answered") return false;
      last = state.result;
      if (last.isDone) return false;
    }
    if (last === undefined) return false;
    this.#pages.push(this.#page(last.continueCursor));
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

  #sync(): void {
    if (this.#pages.length === 0) return;
    const pages: (readonly Item[])[] = [];
    // As Convex's `usePaginatedQuery`: the pages in order up to the first still loading.
    let partial = false;
    let first: PaginationResult<Item> | undefined;
    let last: PaginationResult<Item> | undefined;
    for (const [at, page] of this.#pages.entries()) {
      const state = page.read();
      if (state.kind === "failed") {
        const previous = this.#snapshot;
        if (
          previous.status !== "Failed" ||
          !Object.is(previous.error, state.error) ||
          !samePages(previous.pages, pages)
        ) {
          this.#snapshot = { pages, status: "Failed", error: state.error };
        }
        return;
      }
      if (state.kind === "asked") {
        partial = true;
        break;
      }
      if (at === 0) first = state.result;
      last = state.result;
      pages.push(state.result.page);
      if (state.result.isDone) break;
    }
    const status: PagesStatus =
      first === undefined
        ? "LoadingFirstPage"
        : partial || last === undefined
          ? "LoadingMore"
          : last.isDone
            ? "Exhausted"
            : "CanLoadMore";
    const previous = this.#snapshot;
    if (previous.status === status && samePages(previous.pages, pages)) return;
    this.#snapshot = { pages, status };
  }

  #changed(): void {
    this.#sync();
    if (this.#snapshot === this.#told) return;
    this.#told = this.#snapshot;
    for (const listener of this.#listeners) listener();
  }
}
