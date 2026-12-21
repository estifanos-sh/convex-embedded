// A paginated query's first page held as `usePaginatedQuery` holds it (convex/react
// `use_paginated_query.ts`): a page whose answer names a `splitCursor` and asks for a split, or
// holds more than twice `initialNumItems`, is replaced by its two halves once both answered. Shared
// by the device and the plain control in `bench/scale.ts`. Never shipped.
import type { Value } from "convex/values";

import { record, text } from "../../src/lib/record.ts";

type Args = Record<string, Value>;
type Subscribe = (args: Args, answered: (answer: unknown) => void) => () => void;

interface Page {
  readonly cursor: string | null;
  stop: () => void;
  last: Record<string, unknown> | undefined;
  /** The two halves replacing this page, until both answered. */
  halves: readonly [Page, Page] | undefined;
}

export class Split {
  #pages: Page[] = [];
  /** Page answers handed, each split half's included. */
  answers = 0;
  /** Pages split so far. */
  splits = 0;

  readonly #subscribe: Subscribe;
  readonly #args: Args;
  readonly #numItems: number;
  readonly #changed: () => void;

  constructor(subscribe: Subscribe, args: Args, numItems: number, changed: () => void) {
    this.#subscribe = subscribe;
    this.#args = args;
    this.#numItems = numItems;
    this.#changed = changed;
    this.#pages = [this.#open(null, undefined)];
  }

  /** The rows every held page lists, in order, as `usePaginatedQuery`'s `results`. */
  get page(): unknown[] {
    return this.#pages.flatMap(({ last }) => (Array.isArray(last?.page) ? last.page : []));
  }

  get held(): number {
    return this.#pages.length;
  }

  stop(): void {
    for (const page of this.#pages) {
      page.stop();
      for (const half of page.halves ?? []) half.stop();
    }
    this.#pages = [];
  }

  #open(cursor: string | null, endCursor: string | undefined): Page {
    const page: Page = { cursor, stop: () => {}, last: undefined, halves: undefined };
    const opts = {
      numItems: this.#numItems,
      cursor,
      ...(endCursor === undefined ? {} : { endCursor }),
    };
    page.stop = this.#subscribe({ ...this.#args, paginationOpts: opts }, (answer) => {
      page.last = record(answer);
      this.answers += 1;
      this.#settle();
      this.#changed();
    });
    return page;
  }

  #settle(): void {
    this.#pages = this.#pages.flatMap((page) => {
      const [first, second] = page.halves ?? [];
      if (first?.last !== undefined && second?.last !== undefined) {
        page.stop();
        return [first, second];
      }
      if (page.halves !== undefined || page.last === undefined) return [page];
      const split = text(page.last.splitCursor);
      const rows = Array.isArray(page.last.page) ? page.last.page.length : 0;
      const status = page.last.pageStatus;
      const end = text(page.last.continueCursor);
      if (
        split === undefined ||
        end === undefined ||
        !(status === "SplitRecommended" || status === "SplitRequired" || rows > this.#numItems * 2)
      )
        return [page];
      this.splits += 1;
      page.halves = [this.#open(page.cursor, split), this.#open(split, end)];
      return [page];
    });
  }
}
