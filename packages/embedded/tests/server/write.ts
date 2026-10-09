import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { settings } from "../testkit/merge/history";
import { Saves } from "../testkit/saves";

vi.setConfig({ testTimeout: 600_000 });

/**
 * A hosted mutation writes a collaborative field with `ctx.db.patch` as it writes any column: a
 * rich text inside a document, marked or not, and a top-level text, each read back as written.
 */
test("a hosted patch of a collaborative field reads back as written", async () => {
  await hegel.testAsync(async (tc) => {
    const saves = new Saves();
    const id = await saves.mutation<string>("create", {});
    const text = tc.draw(gs.text({ alphabet: "ab ", minSize: 2, maxSize: 6 }));
    const from = tc.draw(gs.integers({ minValue: 0, maxValue: text.length - 1 }));
    const to = tc.draw(gs.integers({ minValue: from + 1, maxValue: text.length }));
    const marks = tc.draw(gs.booleans())
      ? [{ from, to, key: "bold", value: tc.draw(gs.sampledFrom([true, "x", 1])) }]
      : [];
    const t0 = tc.draw(gs.text({ alphabet: "cd", minSize: 1, maxSize: 4 }));
    const value = { plan: { content: { text, marks } }, t0 };
    await saves.mutation("write", { id, value });
    expect(await saves.mutation("get", { id })).toEqual(value);
  }, settings(10));
});
