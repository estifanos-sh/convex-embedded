import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { PaginationOptions, PaginationResult } from "convex/server";
import { expect, test } from "vitest";

import { Pages, type PageWatch } from "../../../app/lib/pages";

const settings = {
  testCases: 300,
  derandomize: true,
  database: hegel.Database.disabled,
  suppressHealthCheck: Object.values(hegel.HealthCheck),
};
const END = "end";

/**
 * A list read newest first, a page at a time, as the device runs a paginated query: a watch's
 * first answer pins where its page ends (its `continueCursor`, the end of the range once done),
 * every later answer reads from the page's start to there, and every watch re-runs on every write.
 */
class List {
  readonly keys = new Set<number>();
  readonly #listeners = new Set<() => void>();

  get rows(): number[] {
    return [...this.keys].sort((left, right) => right - left);
  }

  write(change: (keys: Set<number>) => void): void {
    change(this.keys);
    for (const listener of this.#listeners) listener();
  }

  watch(options: PaginationOptions): PageWatch<number> {
    let pinned: string | undefined;
    return {
      onUpdate: (callback) => {
        this.#listeners.add(callback);
        return () => this.#listeners.delete(callback);
      },
      localQueryResult: () => {
        const result = this.page({ ...options, endCursor: options.endCursor ?? pinned });
        pinned ??= result.continueCursor;
        return result;
      },
    };
  }

  private page(options: PaginationOptions): PaginationResult<number> {
    if (options.cursor === END) return { page: [], isDone: true, continueCursor: END };
    const after = options.cursor === null ? Infinity : Number(options.cursor);
    const end = options.endCursor ?? undefined;
    const rest = this.rows.filter((key) => key < after);
    const page =
      end === undefined
        ? rest.slice(0, options.numItems)
        : end === END
          ? rest
          : rest.filter((key) => key >= Number(end));
    const exhausted = page.length === rest.length;
    const last = page.at(-1);
    return {
      page,
      isDone: end === undefined ? exhausted : end === END,
      continueCursor:
        end !== undefined ? end : exhausted || last === undefined ? END : String(last),
    };
  }
}

test("under drawn inserts above, between and below loaded pages, deletes and loads, draining the pages lists every row once, newest first", () => {
  hegel.test((tc) => {
    const list = new List();
    const initial = tc.draw(
      gs.arrays(gs.integers({ minValue: 0, maxValue: 1_000 }), { maxSize: 60 }),
    );
    list.write((keys) => initial.forEach((key) => keys.add(key)));
    const pages = new Pages<number>(
      (options) => list.watch(options),
      tc.draw(gs.integers({ minValue: 1, maxValue: 8 })),
      String,
    );
    const stop = pages.subscribe(() => undefined);
    const steps = tc.draw(gs.integers({ minValue: 0, maxValue: 20 }));
    for (let step = 0; step < steps; step += 1) {
      const kind = tc.draw(gs.sampledFrom(["load", "insert", "delete"] as const));
      if (kind === "load") pages.loadMore();
      else if (kind === "insert") {
        const key = tc.draw(gs.integers({ minValue: 0, maxValue: 2_000 }));
        list.write((keys) => keys.add(key));
      } else if (list.keys.size > 0) {
        const key = tc.draw(gs.sampledFrom(list.rows));
        list.write((keys) => keys.delete(key));
      }
    }
    while (pages.loadMore());
    expect(pages.snapshot.status).toBe("Exhausted");
    expect(pages.snapshot.results).toEqual(list.rows);
    stop();
  }, settings);
});
