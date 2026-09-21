import { afterAll, beforeAll, describe, expect, test } from "vitest";

import { Parity, ids, type Plan } from "../../testkit/parity";
import { nextUpdate } from "../../testkit/runtime";
import { pluck } from "../../testkit/value";

// Convex reruns a subscribed query whenever a document it read changes; `convex-test` has no
// subscriptions, so these hold the embedded runtime to that rule on its own.
let parity: Parity;
let seeded: { hosted: string[]; embedded: string[] };

beforeAll(async () => {
  parity = await Parity.open("parity_watch");
  seeded = ids(
    await parity.step("mutation", "seed", {
      docs: [
        { kind: "a", rank: 1, tag: "x" },
        { kind: "a", rank: 2 },
        { kind: "c", rank: 1 },
      ],
    }),
  );
});

afterAll(() => parity.close());

function watching(plan: Plan): { updates: unknown[]; stop: () => void } {
  const updates: unknown[] = [];
  const stop = parity.runner.watch("parity:query", { plan }, (value) => updates.push(value));
  return { updates, stop };
}

const settled = () => new Promise((resolve) => setTimeout(resolve, 50));

describe("watch invalidation", () => {
  test("a row leaving an index range, and one entering it, each rerun the query once", async () => {
    const { updates, stop } = watching({ index: "by_kind_rank", kind: "a", terminal: "collect" });
    expect(pluck(await nextUpdate(updates, 0), "rank")).toEqual([1, 2]);

    await parity.one("embedded", "mutation", "patch", {
      id: seeded.embedded[1],
      partial: { kind: "b" },
    });
    expect(pluck(await nextUpdate(updates, 1), "rank")).toEqual([1]);

    await parity.one("embedded", "mutation", "patch", {
      id: seeded.embedded[2],
      partial: { rank: 3 },
    });
    await settled();
    expect(updates).toHaveLength(2);

    await parity.one("embedded", "mutation", "patch", {
      id: seeded.embedded[2],
      partial: { kind: "a" },
    });
    expect(pluck(await nextUpdate(updates, 2), "rank")).toEqual([1, 3]);
    stop();
  });

  test("a write that leaves the result unchanged does not notify", async () => {
    const { updates, stop } = watching({
      filters: [{ op: "neq", args: [{ f: "kind" }, "a"] }],
      terminal: "collect",
    });
    const first = await nextUpdate(updates, 0);
    expect(pluck(first, "kind")).toEqual(["b"]);

    await parity.one("embedded", "mutation", "patch", {
      id: seeded.embedded[0],
      partial: { tag: "x" },
    });
    await parity.one("embedded", "mutation", "insert", { doc: { kind: "a", rank: 9 } });
    await settled();
    expect(updates).toHaveLength(1);

    await parity.one("embedded", "mutation", "patch", {
      id: seeded.embedded[1],
      partial: { rank: 7 },
    });
    expect(pluck(await nextUpdate(updates, 1), "rank")).toEqual([7]);
    stop();
  });

  test("a deleted row read by a point lookup reruns the query", async () => {
    const { updates, stop } = watching({ index: "by_kind_rank", kind: "b", terminal: "first" });
    expect(await nextUpdate(updates, 0)).toMatchObject({ rank: 7 });
    await parity.one("embedded", "mutation", "remove", { id: seeded.embedded[1] });
    expect(await nextUpdate(updates, 1)).toBeNull();
    stop();
  });
});
