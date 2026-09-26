import { describe, expect, test } from "vitest";

import { IndexKey } from "../../src/server/key";
import { App } from "../testkit/app";

const hex = (bytes: ArrayBuffer) => Buffer.from(bytes).toString("hex");
const rowTopic = (table: string, id: string) =>
  hex(IndexKey.topic([table, null, id]).slice().buffer);

/** Team `a` with `rows` issues and `user` a member, beside `tenants` other teams of `rows` issues. */
async function tenants(app: App, tenants: number, rows: number) {
  await app.seed(async (ctx) => {
    for (let team = 0; team <= tenants; team += 1) {
      const name = team === 0 ? "a" : `t${team}`;
      await ctx.db.insert("members", { team: name, user: team === 0 ? "u" : `u${team}` });
      for (let row = 0; row < rows; row += 1) {
        await ctx.db.insert("issues", { team: name, title: `${name}-${row}` });
      }
    }
  });
}

describe("topics a replicated query's reads depend on", () => {
  test("tenants: a team's page reads the same topics whether 10 or 100 other teams write beside it", async () => {
    const counts: number[] = [];
    const topics: string[][] = [];
    for (const others of [10, 100]) {
      const app = new App();
      await tenants(app, others, 20);
      const { rows, reads } = await app.capture("u", "app:issues", {
        team: "a",
        paginationOpts: { numItems: 10, cursor: null },
      });
      const own = new Set(rows.map((row) => rowTopic(row.table, row.rowId)));
      const ranges = reads.filter((read) => read.shape !== undefined);
      // The membership check and the issue range, each one topic whatever the other tenants hold.
      expect(ranges).toHaveLength(2);
      expect(
        reads.filter((read) => read.shape === undefined).map((read) => hex(read.topic)),
      ).toEqual([...own]);
      expect(rows).toHaveLength(11);
      counts.push(reads.length);
      topics.push(ranges.map((read) => hex(read.topic)));
    }
    expect(counts[1]).toBe(counts[0]);
    expect(topics[1]).toEqual(topics[0]);
  });

  test("follows: the first page of a user's follows reads one range and its rows at 1k and 10k follows", async () => {
    const counts: number[] = [];
    for (const total of [1_000, 10_000]) {
      const app = new App();
      const followedIds: string[] = [];
      for (let start = 0; start < total; start += 2_000) {
        await app.seed(async (ctx) => {
          for (let index = start; index < Math.min(total, start + 2_000); index += 1) {
            const issue = await ctx.db.insert("issues", { team: "a", title: `${index}` });
            const user = index % 10 === 0 ? "u" : `u${index % 10}`;
            await ctx.db.insert("follows", { user, issue });
            if (user === "u") followedIds.push(issue);
          }
        });
      }
      const { reads } = await app.capture("u", "app:followed", {
        paginationOpts: { numItems: 64, cursor: null },
      });
      expect(reads.filter((read) => read.shape !== undefined)).toHaveLength(1);
      counts.push(reads.length);
      // One followed issue changing reaches exactly one of the page's topics: its own row.
      const changed = rowTopic("issues", followedIds[3] ?? "");
      expect(reads.filter((read) => hex(read.topic) === changed)).toHaveLength(1);
    }
    expect(counts).toEqual([1 + 64 + 64, 1 + 64 + 64]);
  }, 60_000);

  test("a page's range covers its prefix up to its last row, and a done page to the prefix's end", async () => {
    const app = new App();
    await tenants(app, 0, 5);
    const first = await app.capture("u", "app:issues", {
      team: "a",
      paginationOpts: { numItems: 3, cursor: null },
    });
    const range = (reads: typeof first.reads) => reads.find((read) => read.page !== undefined);
    const paged = range(first.reads);
    expect(paged).toBeDefined();
    expect(hex(paged?.lo ?? new ArrayBuffer(0))).toBe("");
    expect(hex(paged?.hi ?? new ArrayBuffer(0))).not.toBe("ff");
    const rest = await app.capture("u", "app:issues", {
      team: "a",
      paginationOpts: { numItems: 3, cursor: first.result.continueCursor },
    });
    expect(rest.result.isDone).toBe(true);
    expect(hex(range(rest.reads)?.hi ?? new ArrayBuffer(0))).toBe("ff");
  });
});
