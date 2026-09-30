import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { settings } from "../testkit/merge/history";
import { Span } from "../testkit/span";

vi.setConfig({ testTimeout: 600_000 });

/**
 * The deployment's side of an app's savepoint that spans a document's blocks: a revision of the
 * document and its blocks' values, taken by one hosted mutation and put back by another, whatever
 * was edited, added or reordered between them.
 */

type Held = { order: string[]; texts: Record<string, string> };

const word = gs.text({ alphabet: "abcdef ", minSize: 1, maxSize: 6 });

test("a hosted savepoint spanning a document's blocks puts back its order and every captured block's text, and drops blocks added since", async () => {
  await hegel.testAsync(async (tc) => {
    const span = new Span();
    const id = await span.mutation<string>("create", {});
    for (let count = tc.draw(gs.integers({ minValue: 0, maxValue: 4 })); count > 0; count -= 1)
      await span.mutation("add", { id, text: tc.draw(word) });
    const saved = await span.query<Held>("get", { id });
    const { revId } = await span.mutation<{ revId: string }>("save", { id });
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 5 })); step > 0; step -= 1) {
      const held = await span.query<Held>("get", { id });
      const action = tc.draw(gs.sampledFrom(["add", "edit", "reverse"] as const));
      const target =
        held.order[
          tc.draw(gs.integers({ minValue: 0, maxValue: 8 })) % Math.max(held.order.length, 1)
        ];
      if (action === "add" || target === undefined)
        await span.mutation("add", { id, text: tc.draw(word) });
      else if (action === "edit")
        await span.mutation("edit", { block: target, text: tc.draw(word) });
      else await span.mutation("reverse", { id });
    }
    await span.mutation("restore", { id, revId });
    expect(await span.query<Held>("get", { id })).toEqual(saved);
  }, settings(10));
});

/**
 * An app's spanning savepoint is one transaction: a 1,000-block document saves and restores within
 * Convex's limits, and what each block costs is the same at 100 and at 1,000 blocks.
 */
test("a spanning savepoint's cost per block is flat from 100 to 1,000 blocks", async () => {
  const cost = async (blocks: number) => {
    const span = new Span();
    const id = await span.mutation<string>("create", {});
    for (let added = 0; added < blocks; added += 250)
      await span.mutation("fill", { id, count: Math.min(250, blocks - added) });
    const saved = await span.measure<{ revId: string }>("save", { id });
    await span.mutation("add", { id, text: "added since" });
    const restored = await span.measure("restore", { id, revId: saved.result.revId });
    expect((await span.query<{ order: string[] }>("get", { id })).order).toHaveLength(blocks);
    return { save: saved.cost, restore: restored.cost };
  };
  const small = await cost(100);
  const large = await cost(1_000);
  for (const step of ["save", "restore"] as const)
    for (const metric of [
      "documentsRead",
      "documentsWritten",
      "bytesRead",
      "bytesWritten",
    ] as const)
      expect(
        large[step][metric],
        `${step} ${metric}: ${small[step][metric]} at 100, ${large[step][metric]} at 1,000`,
      ).toBeLessThanOrEqual(small[step][metric] * 10 + 4096);
});
