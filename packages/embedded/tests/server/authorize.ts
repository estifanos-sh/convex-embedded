import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { makeFunctionReference } from "convex/server";
import { expect, test, vi } from "vitest";

import { App, REPLICA, runtime } from "../testkit/app";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 600_000 });

type Opened = { pageId: string; members: { rowId: string }[]; continueCursor: string | null };

/** A page of `size` wide rows from `cursor`, opened by `user` for `replicaId`. */
async function open(
  app: App,
  user: string,
  cursor: string | null,
  size: number,
  replicaId = REPLICA,
): Promise<Opened> {
  const { answered } = await app.page(user, {
    kind: "open",
    replicaId,
    functionName: "app:wide",
    args: { paginationOpts: { numItems: size, cursor }, fields: 8 },
  });
  const [page] = answered.pages;
  if (page === undefined || !("members" in page)) throw new Error("the page answered no rows");
  return page as unknown as Opened;
}

/**
 * Law: a history read answers only for a row the page it names holds now, under the identity and
 * replica that hold the page, and only for a field that row replicates: whichever page of a
 * paginated query holds the row. Any other field it names answers `stale` and reads no history.
 */
test("a history read answers for the rows the page it names holds, and no other", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new App();
    const size = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:widen"), { count: 3 * size });
    });
    const first = await open(app, "u", null, size);
    const second = await open(app, "u", first.continueCursor, size);
    const row = (page: Opened) =>
      page.members[tc.draw(gs.integers({ minValue: 0, maxValue: page.members.length - 1 }))]
        ?.rowId ?? "";
    const held = row(second);
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:touch"), { id: held, edit: 1 });
    });
    const read = (user: string, page: Opened, rowId: string, field: string, replicaId = REPLICA) =>
      app
        .as(user)
        .query(makeFunctionReference<"query">("app:pull"), {
          request: {
            kind: "causal",
            replicaId,
            epoch: 0,
            pageId: page.pageId,
            runtime,
            reads: [{ table: "wide", rowId, field, cursor: null }],
          },
        })
        .then((answered) => (answered as { answers?: unknown[] }).answers?.[0] ?? answered);
    const answered = await read("u", second, held, "f0");
    expect(answered).toMatchObject({ isDone: true });
    expect((answered as { effects: unknown[] }).effects.length).toBeGreaterThan(0);
    expect(await read("u", second, row(first), "f0")).toEqual({ kind: "stale" });
    expect(await read("u", second, held, "at")).toEqual({ kind: "stale" });
    expect(await read("v", second, held, "f0")).toEqual({ kind: "stale" });
    const other = "fedcba9876543210fedcba9876543210";
    expect(await read("u", second, held, "f0", other)).toEqual({ kind: "stale" });
  }, settings(4));
});
