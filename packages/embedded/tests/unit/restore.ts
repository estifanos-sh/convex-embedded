import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { list as revisionList, restore as revisionRestore } from "../../src/component/rev";
import { record } from "../../src/lib/record";
import { database } from "../testkit/database";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";

const at = { table: "documents", rowId: "documents:1" };

/** A page as the list answers it, its revisions by id. */
function decodePage(value: unknown): {
  page: Array<{ revId: string }>;
  isDone: boolean;
  continueCursor: string;
} {
  const fields = record(value);
  const page = Array.isArray(fields?.page) ? fields.page : [];
  return {
    page: page.map((row: unknown) => ({ revId: String(record(row)?.revId) })),
    isDone: fields?.isDone === true,
    continueCursor: String(fields?.continueCursor),
  };
}
const scheduler = { runAfter: async () => null };

function revision(index: number, createdAt: number) {
  return {
    _id: `revisions:${index}`,
    revId: `r${index}`,
    groupId: `g${index}`,
    ...at,
    origin: "savepoint",
    status: "retained",
    deleted: false,
    value: { title: `${index}` },
    createdAt,
  };
}

type Held = ReturnType<typeof revision> & { parentRevId?: string };

const older = (a: Held, b: Held) =>
  a.createdAt < b.createdAt || (a.createdAt === b.createdAt && a.revId < b.revId);

/**
 * A restore records the revision it displaces as its parent exactly when that one is older, so
 * every parent edge points to an older revision and the lineage never closes a cycle, however
 * the restores run; and a restore reads the same revision rows whatever the lineage behind them.
 */
test("a restore's parent is the older revision it displaces, and costs no lineage walk", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 2, maxValue: 12 }));
    const times = tc.draw(
      gs.arrays(gs.integers({ minValue: 1, maxValue: 6 }), { minSize: count, maxSize: count }),
    );
    const restores = tc.draw(
      gs.arrays(gs.integers({ minValue: 0, maxValue: count - 1 }), { minSize: 1, maxSize: 24 }),
    );
    const store = database({ revisions: times.map((time, index) => revision(index, time)) });
    const held = store.table("revisions") as Held[];
    const byId = (revId: string | undefined) => held.find((row) => row.revId === revId);
    let reads: number | undefined;
    for (const index of restores) {
      const target = held[index];
      const prior = held.find((row) => row.status === "active");
      const before = target.parentRevId;
      const queries = store.queries("revisions");
      await fn.invoke(revisionRestore, { db: store.db, scheduler }, { ...at, revId: target.revId });
      const spent = store.queries("revisions") - queries;
      if (prior !== undefined && prior !== target) {
        expect(spent).toBe(reads ?? spent);
        reads = spent;
      }
      expect(held.filter((row) => row.status === "active")).toEqual([target]);
      const expected =
        prior !== undefined && prior !== target && older(prior, target) ? prior.revId : before;
      expect(target.parentRevId).toBe(expected);
      for (const row of held) {
        const parent = byId(row.parentRevId);
        if (row.parentRevId !== undefined) expect(parent && older(parent, row)).toBe(true);
      }
    }
  }, settings(200));
});

/**
 * A page asked to run to its `endCursor` returns every revision up to that row, as Convex's
 * reactive pagination does, however many there are.
 */
test("a revision page runs to its end cursor whatever the row count", async () => {
  await hegel.testAsync(async (tc) => {
    const count = tc.draw(gs.integers({ minValue: 1, maxValue: 2_500 }));
    const store = database({
      revisions: Array.from({ length: count }, (_, index) => revision(index, index + 1)),
    });
    const read = (paginationOpts: {
      numItems: number;
      cursor: string | null;
      endCursor?: string | null;
    }) => fn.invoke(revisionList, { db: store.db }, { where: at, paginationOpts }).then(decodePage);
    const paged: string[] = [];
    let cursor: string | null = null;
    for (;;) {
      const page = await read({ numItems: 64, cursor });
      paged.push(...page.page.map((row) => row.revId));
      cursor = page.continueCursor;
      if (page.isDone || paged.length === count) break;
    }
    const first = await read({ numItems: 1, cursor: null });
    const whole = await read({ numItems: 1, cursor: first.continueCursor, endCursor: cursor });
    expect([...first.page, ...whole.page].map((row) => row.revId)).toEqual(paged);
  }, settings(20));
});
