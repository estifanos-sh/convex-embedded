import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexHttpClient } from "convex/browser";
import type { PaginationResult } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { api } from "../fixture/convex/_generated/api";
import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { fixtureRemoteUrl } from "../testkit/remote";
import { temporaryPath } from "../testkit/runtime";

/**
 * The device answers a search as the deployment does over the same rows: drawn rows are written
 * to the fixture's hosted `notes` and to a device store declaring the same search index, in the
 * same order, and every drawn query finds the same rows on both in the same order, prefix-only
 * matches included. Words are drawn with case, separators, a final sigma, an `ß`, and tokens of 31
 * and 32 UTF-8 bytes around the analyzer's length limit; queries run past its 16 tokens.
 */

const schema = defineEmbeddedSchema({
  notes: localTable({
    key: v.number(),
    body: v.string(),
    team: v.optional(v.string()),
  }).searchIndex("search_body", { searchField: "body", filterFields: ["team"] }),
});
const local = defineLocal(schema);

const notes = {
  insert: local.mutation({
    args: {
      rows: v.array(v.object({ key: v.number(), body: v.string(), team: v.optional(v.string()) })),
    },
    handler: async (ctx, { rows }) => {
      for (const row of rows) await ctx.db.insert("notes", row);
    },
  }),
  find: local.query({
    args: { query: v.string(), team: v.optional(v.union(v.string(), v.null())) },
    handler: async (ctx, { query, team }) => {
      const found = await ctx.db
        .query("notes")
        .withSearchIndex("search_body", (q) =>
          team === undefined
            ? q.search("body", query)
            : q.search("body", query).eq("team", team ?? undefined),
        )
        .take(1024);
      return found.map((note) => note.key);
    },
  }),
};

interface Row {
  key: number;
  body: string;
  team?: string;
}

const WORDS = [
  "ant",
  "anchor",
  "and",
  "bee",
  "beetle",
  "cat",
  "category",
  "dog",
  "émile",
  "x9",
  "λόγος",
  "straße",
  "#31",
  "#32",
];
const SEPARATORS = [" ", ", ", "-", ".", "_", "/"];
const TEAMS = ["red", "blue"];

function render(tc: hegel.TestCase, words: readonly string[]): string {
  return words
    .map((word) => {
      const style = tc.draw(gs.integers({ minValue: 0, maxValue: 2 }));
      if (style === 1) return word.toUpperCase();
      if (style === 2) return `${word.charAt(0).toUpperCase()}${word.slice(1)}`;
      return word;
    })
    .map((word, at) => (at === 0 ? word : `${tc.draw(gs.sampledFrom(SEPARATORS))}${word}`))
    .join("");
}

function drawWords(tc: hegel.TestCase, least: number, most: number): string[] {
  const count = tc.draw(gs.integers({ minValue: least, maxValue: most }));
  return Array.from({ length: count }, () => tc.draw(gs.sampledFrom(WORDS)));
}

/**
 * `words` in the vocabulary of one run: each behind the run's tag, so no other run's term matches;
 * `#n` is a token of `n` UTF-8 bytes with the tag.
 */
function tagged(tag: string, words: readonly string[]): string[] {
  return words.map((word) =>
    word.startsWith("#")
      ? `${tag}${"l".repeat(Number(word.slice(1)) - tag.length)}`
      : `${tag}${word}`,
  );
}

describe("search parity", () => {
  // Both sides hold every row the deployment holds, since its statistics are over its whole index;
  // each run's words carry its own tag, so its terms match only its own rows.
  test("the device finds what the deployment finds, in its order, for drawn rows and queries", async () => {
    const hosted = new ConvexHttpClient(fixtureRemoteUrl());
    const store = await openNativeStore(nativeModule().Store, temporaryPath("search-parity"));
    try {
      await store.setup(schema.runtime);
      const runner = new LocalRunner({}, store, schema.runtime, {
        localModules: { "local/notes": () => Promise.resolve(notes) },
      });
      await runner.local.ready;
      // The deployment keeps the notes of earlier runs; the device starts from the same rows.
      let next = 0;
      for (let cursor: string | null = null; ;) {
        const held: PaginationResult<Row> = await hosted.query(api.search.all, {
          paginationOpts: { numItems: 1000, cursor },
        });
        await runner.mutation(notes.insert, { rows: held.page });
        for (const row of held.page) next = Math.max(next, row.key);
        if (held.isDone) break;
        cursor = held.continueCursor;
      }
      const invocation = crypto.randomUUID().replaceAll("-", "").slice(0, 8);
      let runs = 0;
      const compared = { orders: 0 };
      try {
        await hegel.testAsync(async (tc) => {
          try {
            const tag = `z${invocation}r${(runs += 1)}`;
            const rows = Array.from(
              { length: tc.draw(gs.integers({ minValue: 0, maxValue: 6 })) },
              () => {
                const team = tc.draw(gs.booleans()) ? tc.draw(gs.sampledFrom(TEAMS)) : undefined;
                const words = tagged(tag, drawWords(tc, 0, 6));
                const key = (next += 1);
                return {
                  key,
                  body: render(tc, words),
                  ...(team === undefined ? {} : { team }),
                };
              },
            );
            try {
              await hosted.mutation(api.search.insert, { rows });
              await runner.mutation(notes.insert, { rows });
            } catch (error) {
              console.error("search parity insert", error);
              throw error;
            }
            for (let at = tc.draw(gs.integers({ minValue: 1, maxValue: 4 })); at > 0; at -= 1) {
              const query = tagged(tag, drawWords(tc, 1, tc.draw(gs.booleans()) ? 4 : 18));
              if (tc.draw(gs.booleans())) {
                const last = query.pop() ?? tag;
                const keep = tc.draw(
                  gs.integers({ minValue: tag.length + 1, maxValue: last.length }),
                );
                query.push([...last].slice(0, keep).join(""));
              }
              const filter = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
              const args = {
                query: render(tc, query),
                ...(filter === 0
                  ? {}
                  : { team: filter === 3 ? null : (TEAMS[filter - 1] ?? null) }),
              };
              const deployment = await hosted.query(api.search.find, args);
              const device = (await runner.query(notes.find, args)) as number[];
              const context = JSON.stringify({ rows, args, device, deployment });
              if (JSON.stringify(device) !== JSON.stringify(deployment)) {
                console.error("search parity", context);
              }
              expect(device, context).toEqual(deployment);
              compared.orders += 1;
            }
          } catch (error) {
            console.error("search parity case", error);
            throw error;
          }
        }, settings(100));

        expect(compared.orders).toBeGreaterThan(0);
      } finally {
        runner.close();
      }
    } finally {
      await store.close();
    }
  }, 900_000);
});
