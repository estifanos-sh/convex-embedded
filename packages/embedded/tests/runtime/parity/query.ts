import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { settings } from "../../testkit/merge/history";

import { MISSING, Parity, at, ids, type Outcome, type Plan } from "../../testkit/parity";

const docs = [
  { kind: "a", rank: 1, tag: "x" },
  { kind: "a", rank: 2, tag: null },
  { kind: "a", rank: 3 },
  { kind: "b", rank: 1, tag: "y", nested: { a: 1, b: "one" } },
  { kind: "b", rank: 2, tag: "x", nested: { a: 2 } },
  { kind: "c", rank: 2.5, big: 7n },
  { kind: "c", rank: -1, big: -7n },
];

let parity: Parity;
let seeded: { hosted: string[]; embedded: string[] };

// Every test gets its own seeded pair: the project shuffles test order, and a sibling's writes would
// otherwise leak into each expectation.
beforeEach(async () => {
  parity = await Parity.open("parity_query");
  seeded = ids(await parity.step("mutation", "seed", { docs }));
});

afterEach(() => parity.close());

/**
 * A page's cursors are opaque and differ per runtime, and `convex-test` recommends a split after
 * scanning a handful of rows where Convex needs thousands; only the rows and `isDone` compare.
 */
function page(outcome: Outcome): Outcome {
  const opaque = new Set(["continueCursor", "splitCursor", "pageStatus"]);
  const mask = (value: unknown): unknown => {
    if (typeof value !== "object" || value === null || !("continueCursor" in value)) return value;
    return {
      ...Object.fromEntries(Object.entries(value).filter(([key]) => !opaque.has(key))),
      continueCursor: typeof value.continueCursor,
    };
  };
  if ("ok" in outcome) return { ok: mask(outcome.ok) };
  if ("convex" in outcome) {
    const data = Object(outcome.convex);
    return { convex: { ...data, result: mask(Reflect.get(data, "result")) } };
  }
  return outcome;
}

async function same(read: Plan): Promise<unknown> {
  const [hosted, embedded] = parity.shapes(await parity.step("query", "query", { plan: read }));
  expect(embedded).toEqual(hosted);
  return embedded;
}

const collect = (read: Omit<Plan, "terminal">): Plan => ({ ...read, terminal: "collect" });

describe("db.query parity", () => {
  test("a full scan is in creation order, and desc reverses it", async () => {
    const asc = await same(collect({}));
    expect(asc).toMatchObject({ ok: docs.map(() => ({})) });
    await same(collect({ order: "desc" }));
  });

  test.each([
    ["eq", { kind: "a" }],
    ["eq desc", { kind: "a", order: "desc" as const }],
    ["eq gt", { kind: "a", lower: { value: 1, inclusive: false } }],
    ["eq gte", { kind: "a", lower: { value: 1, inclusive: true } }],
    ["eq lt", { kind: "a", upper: { value: 3, inclusive: false } }],
    ["eq lte", { kind: "a", upper: { value: 3, inclusive: true } }],
    [
      "eq gt lte desc",
      {
        kind: "a",
        lower: { value: 1, inclusive: false },
        upper: { value: 3, inclusive: true },
        order: "desc" as const,
      },
    ],
    [
      "eq gte lt empty",
      { kind: "b", lower: { value: 2, inclusive: true }, upper: { value: 2, inclusive: false } },
    ],
    ["eq on a fractional rank", { kind: "c", lower: { value: 0, inclusive: true } }],
    ["eq missing kind", { kind: "z" }],
  ])("withIndex bounds: %s", async (_name, read) => {
    await same(collect({ index: "by_kind_rank", ...read }));
  });

  test("an optional index field distinguishes null from missing", async () => {
    await same(collect({ index: "by_tag", tag: null }));
    await same(collect({ index: "by_tag", tag: MISSING }));
    await same(collect({ index: "by_tag", tag: "x" }));
    await same(collect({ index: "by_tag" }));
    await same(collect({ index: "by_tag", order: "desc" }));
  });

  test.each([
    ["eq nested", { op: "eq", args: [{ f: "nested.a" }, 2] }],
    ["eq nested missing", { op: "eq", args: [{ f: "nested.b" }, MISSING] }],
    ["neq", { op: "neq", args: [{ f: "kind" }, "a"] }],
    ["gte number", { op: "gte", args: [{ f: "rank" }, 2] }],
    ["int64", { op: "eq", args: [{ f: "big" }, 7n] }],
    [
      "or",
      {
        op: "or",
        args: [
          { op: "eq", args: [{ f: "kind" }, "a"] },
          { op: "eq", args: [{ f: "kind" }, "c"] },
        ],
      },
    ],
    [
      "and not",
      {
        op: "and",
        args: [
          { op: "eq", args: [{ f: "kind" }, "a"] },
          { op: "not", args: [{ op: "eq", args: [{ f: "tag" }, "x"] }] },
        ],
      },
    ],
    ["arithmetic", { op: "eq", args: [{ op: "add", args: [{ f: "rank" }, 1] }, 3] }],
    ["mod", { op: "eq", args: [{ op: "mod", args: [{ f: "rank" }, 2] }, 0] }],
    ["literal true", true],
    ["literal false", false],
    ["tag null", { op: "eq", args: [{ f: "tag" }, null] }],
    ["tag missing", { op: "eq", args: [{ f: "tag" }, MISSING] }],
  ])("filter: %s", async (_name, filter) => {
    await same(collect({ filters: [filter] }));
  });

  // Convex orders values of different types by type (undefined, null, int64, float64, boolean,
  // string, ...); `convex-test` compares with JavaScript's `<`, so only the embedded side is checked.
  test("comparisons across types follow Convex's type order", async () => {
    const [, numbersBeforeStrings] = parity.shapes(
      await parity.step("query", "query", {
        plan: collect({ filters: [{ op: "lt", args: [{ f: "rank" }, "0"] }] }),
      }),
    );
    expect(numbersBeforeStrings).toMatchObject({ ok: docs.map(() => ({})) });
    const [, stringsAfterBigints] = parity.shapes(
      await parity.step("query", "query", {
        plan: collect({ filters: [{ op: "gt", args: [{ f: "kind" }, 100n] }] }),
      }),
    );
    expect(stringsAfterBigints).toMatchObject({ ok: docs.map(() => ({})) });
    const [, negated] = parity.shapes(
      await parity.step("query", "query", {
        plan: collect({ filters: [{ op: "eq", args: [{ op: "neg", args: [{ f: "rank" }] }, 1] }] }),
      }),
    );
    expect(negated).toMatchObject({ ok: [{ rank: -1 }] });
  });

  test("filter on _creationTime and _id", async () => {
    const [hosted, embedded] = await parity.step("query", "query", { plan: collect({}) });
    if (!("ok" in hosted) || !("ok" in embedded)) throw new Error("scan failed");
    const third = (o: unknown) => (Array.isArray(o) ? o[2] : undefined);
    const byTime = (doc: unknown) => ({
      op: "gt",
      args: [{ f: "_creationTime" }, Reflect.get(Object(doc), "_creationTime")],
    });
    const byId = (doc: unknown) => ({
      op: "eq",
      args: [{ f: "_id" }, Reflect.get(Object(doc), "_id")],
    });
    for (const filter of [byTime, byId]) {
      const [h, e] = parity.shapes(
        await parity.step("query", "query", {
          hosted: { plan: collect({ filters: [filter(third(hosted.ok))] }) },
          embedded: { plan: collect({ filters: [filter(third(embedded.ok))] }) },
        }),
      );
      expect(e).toEqual(h);
    }
  });

  test.each([
    ["first", { terminal: "first" as const }],
    ["first desc", { terminal: "first" as const, order: "desc" as const }],
    ["first of nothing", { terminal: "first" as const, kind: "z" }],
    [
      "unique of one",
      { terminal: "unique" as const, kind: "b", lower: { value: 2, inclusive: true } },
    ],
    ["unique of nothing", { terminal: "unique" as const, kind: "z" }],
    ["take 2", { terminal: { take: 2 } }],
    ["take 0", { terminal: { take: 0 } }],
    ["take beyond", { terminal: { take: 99 }, kind: "b" }],
  ])("terminal: %s", async (_name, read) => {
    await same({ index: "by_kind_rank", ...read });
  });

  test("unique() over several rows names the table in the error", async () => {
    const [h, e] = await parity.step("query", "query", {
      plan: { index: "by_kind_rank", kind: "a", terminal: "unique" },
    });
    expect(
      "error" in h &&
        h.error.startsWith("unique() query returned more than one result from table items"),
    ).toBe(true);
    expect(
      "error" in e &&
        e.error.startsWith("unique() query returned more than one result from table items"),
    ).toBe(true);
  });

  test("take rejects a negative and a fractional count", async () => {
    for (const take of [-1, 1.5]) {
      const [h, e] = await parity.step("query", "query", { plan: { terminal: { take } } });
      expect("error" in h).toBe(true);
      expect("error" in e).toBe(true);
    }
  });

  /**
   * Every page of a read on both sides, as shapes. A page that fills exactly at the last row is
   * reported done by `convex-test` and not done by Convex, which answers one more empty page; the
   * walk stops at the first done or empty page and compares the pages before it.
   */
  async function pages(read: Omit<Plan, "terminal">, numItems: number): Promise<unknown[][]> {
    const walk = async (side: "hosted" | "embedded"): Promise<unknown[]> => {
      const out: unknown[] = [];
      let cursor: string | null = null;
      for (let count = 0; count < 10; count += 1) {
        const plan: Plan = { ...read, terminal: { paginate: { numItems, cursor } } };
        const outcomes = await parity.step("query", "query", {
          hosted: side === "hosted" ? { plan } : { plan: collect({ kind: "z" }) },
          embedded: side === "embedded" ? { plan } : { plan: collect({ kind: "z" }) },
        });
        const outcome = outcomes[side === "hosted" ? 0 : 1];
        const shaped = parity.shapes([page(outcome), page(outcome)])[side === "hosted" ? 0 : 1];
        if (!("ok" in outcome)) return [...out, shaped];
        const result = Object(outcome.ok);
        const rows: unknown[] = Reflect.get(result, "page");
        const masked =
          rows.length === numItems
            ? { ok: { ...Object(Reflect.get(Object(shaped), "ok")), isDone: "full" } }
            : shaped;
        if (rows.length === 0 || result.isDone === true) {
          return rows.length === 0 ? out : [...out, masked];
        }
        out.push(masked);
        cursor = String(result.continueCursor);
      }
      throw new Error("pagination did not finish");
    };
    return [await walk("hosted"), await walk("embedded")];
  }

  test("pagination walks the same pages, forward and desc, with and without an index", async () => {
    for (const read of [
      { index: "by_kind_rank" as const },
      { index: "by_kind_rank" as const, order: "desc" as const },
      {},
      { index: "by_kind_rank" as const, kind: "a" },
      { filters: [{ op: "neq", args: [{ f: "kind" }, "a"] }] },
    ]) {
      const [hosted, embedded] = await pages(read, 3);
      expect(embedded).toEqual(hosted);
    }
  });

  test("a page after the last row is done on both", async () => {
    const first = await parity.step("query", "query", {
      plan: {
        kind: "c",
        index: "by_kind_rank",
        terminal: { paginate: { numItems: 5, cursor: null } },
      },
    });
    const [h, e] = parity.shapes([page(first[0]), page(first[1])]);
    expect(e).toEqual(h);
    expect(e).toMatchObject({ ok: { isDone: true } });
  });

  test("a cursor from another read is refused, not walked", async () => {
    const first = await parity.step("query", "query", {
      plan: {
        index: "by_kind_rank",
        kind: "a",
        terminal: { paginate: { numItems: 1, cursor: null } },
      },
    });
    const cursor = (o: Outcome) =>
      "ok" in o ? String(Reflect.get(Object(o.ok), "continueCursor")) : null;
    for (const read of [
      { index: "by_kind_rank" as const, kind: "b" },
      { index: "by_kind_rank" as const },
      { index: "by_kind_rank" as const, kind: "a", order: "desc" as const },
      {},
    ]) {
      const [, e] = await parity.step("query", "query", {
        hosted: {
          plan: { ...read, terminal: { paginate: { numItems: 1, cursor: cursor(first[0]) } } },
        },
        embedded: {
          plan: { ...read, terminal: { paginate: { numItems: 1, cursor: cursor(first[1]) } } },
        },
      });
      expect(e).toEqual({
        error:
          "Tried to run a query starting from a cursor, but it looks like this cursor is from a different query.",
        name: "ConvexEmbeddedInvalidArgumentError",
      });
    }
  });

  test("a cursor stays valid across an insert and a delete between pages", async () => {
    const step = async (cursors: [string | null, string | null]) => {
      const outcomes = await parity.step("query", "query", {
        hosted: {
          plan: {
            index: "by_kind_rank",
            terminal: { paginate: { numItems: 2, cursor: cursors[0] } },
          },
        },
        embedded: {
          plan: {
            index: "by_kind_rank",
            terminal: { paginate: { numItems: 2, cursor: cursors[1] } },
          },
        },
      });
      const [h, e] = parity.shapes([page(outcomes[0]), page(outcomes[1])]);
      expect(Reflect.get(Object(e), "ok").page).toEqual(Reflect.get(Object(h), "ok").page);
      const next = (o: Outcome) =>
        "ok" in o ? String(Reflect.get(Object(o.ok), "continueCursor")) : null;
      return [next(outcomes[0]), next(outcomes[1])] satisfies [string | null, string | null];
    };
    const after = await step([null, null]);
    await parity.step("mutation", "seed", {
      docs: [
        { kind: "a", rank: 1.5 },
        { kind: "a", rank: 0 },
      ],
    });
    const [h, e] = await parity.step("mutation", "remove", at(seeded, 2, "id"));
    expect(e).toEqual(h);
    const later = await step(after);
    await step(later);
  });

  test("a query inside a mutation sees staged inserts, patches, and deletes in index order", async () => {
    const patches = (side: string[]) => [
      { id: side[3], partial: { rank: 9 } },
      { id: side[4], partial: null },
    ];
    for (const read of [
      collect({ index: "by_kind_rank" }),
      collect({ index: "by_kind_rank", kind: "b" }),
      collect({ index: "by_kind_rank", order: "desc" }),
      { index: "by_kind_rank" as const, terminal: { take: 3 } },
      { index: "by_kind_rank" as const, kind: "b", terminal: "first" as const },
      { index: "by_kind_rank" as const, terminal: { paginate: { numItems: 4, cursor: null } } },
    ]) {
      const outcomes = await parity.step("mutation", "queryInMutation", {
        hosted: {
          docs: [
            { kind: "b", rank: 0.5 },
            { kind: "b", rank: 3 },
          ],
          plan: read,
          patches: patches(seeded.hosted),
          rollback: true,
        },
        embedded: {
          docs: [
            { kind: "b", rank: 0.5 },
            { kind: "b", rank: 3 },
          ],
          plan: read,
          patches: patches(seeded.embedded),
          rollback: true,
        },
      });
      const [h, e] = parity.shapes([page(outcomes[0]), page(outcomes[1])]);
      expect(h).toHaveProperty("convex");
      expect(e).toEqual(h);
    }
  });
});

/**
 * Laws over drawn reads: each read answers on the device exactly as Convex answers it, with
 * `convex-test` standing for the deployment. Filter comparisons and arithmetic are
 * https://docs.convex.dev/database/reading-data/filters (`q.lt(l, r)` is `l < r`, `q.mod` is
 * `l % r`); an index range is equalities, then an optional lower and upper bound, read in index
 * order or reversed by `.order("desc")` (https://docs.convex.dev/database/reading-data/indexes/).
 */
describe("db.query answers as Convex does", () => {
  const comparisons = ["eq", "neq", "lt", "lte", "gt", "gte"] as const;
  const ranks = [-1, 0, 1, 1.5, 2, 2.5, 3, 4];

  test("a filter comparing a field to a value keeps the rows Convex keeps", async () => {
    await hegel.testAsync(async (tc) => {
      const op = tc.draw(gs.sampledFrom(comparisons));
      const [field, value] = tc.draw(
        gs.oneOf(
          gs.tuples(gs.just("rank"), gs.sampledFrom<unknown>(ranks)),
          gs.tuples(gs.just("kind"), gs.sampledFrom<unknown>(["", "a", "b", "bb", "c", "d"])),
        ),
      );
      const flipped = tc.draw(gs.booleans());
      const args = flipped ? [value, { f: field }] : [{ f: field }, value];
      await same(collect({ filters: [{ op, args }] }));
    }, settings(60));
  });

  test("filter arithmetic over a field computes what Convex computes", async () => {
    await hegel.testAsync(async (tc) => {
      const arithmetic = tc.draw(gs.sampledFrom(["add", "sub", "mul", "div", "mod"]));
      const operand = tc.draw(gs.sampledFrom([-2, 1, 2, 0.5]));
      const op = tc.draw(gs.sampledFrom(comparisons));
      const bound = tc.draw(gs.sampledFrom([-2, 0, 1, 2, 3, 4, 5]));
      await same(
        collect({
          filters: [{ op, args: [{ op: arithmetic, args: [{ f: "rank" }, operand] }, bound] }],
        }),
      );
    }, settings(60));
  });

  test("an index range with drawn bounds and order reads the rows Convex reads", async () => {
    await hegel.testAsync(async (tc) => {
      const kind = tc.draw(gs.sampledFrom(["a", "b", "c", "z"]));
      const side = gs.optional(
        gs.record({ value: gs.sampledFrom(ranks), inclusive: gs.booleans() }),
      );
      const lower = tc.draw(side);
      const upper = tc.draw(side);
      const order = tc.draw(gs.sampledFrom(["asc", "desc"] as const));
      await same(
        collect({
          index: "by_kind_rank",
          kind,
          order,
          ...(lower === null ? {} : { lower }),
          ...(upper === null ? {} : { upper }),
        }),
      );
    }, settings(60));
  });
});
