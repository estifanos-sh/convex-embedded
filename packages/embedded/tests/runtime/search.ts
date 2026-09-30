import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { paginationOptsValidator, type PaginationResult } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/**
 * `withSearchIndex` on the device reads the store's search index as a query: a row matches when
 * its search field holds a query term (the last as a prefix) and every `eq` filter holds, and a
 * watch of a search re-runs on every write to its table, since a write anywhere in the table can
 * move the BM25 statistics every score reads. A mutation's search reads its own staged writes as
 * a query run after it commits would, and pages chained by `continueCursor` tile the answer.
 * Rows are drawn as word lists, so the model knows their terms without tokenizing.
 */

const schema = defineEmbeddedSchema({
  notes: localTable({ body: v.string(), team: v.optional(v.string()) }).searchIndex("search_body", {
    searchField: "body",
    filterFields: ["team"],
  }),
});
const local = defineLocal(schema);

const WORDS = ["ant", "anchor", "bee", "beetle", "cat", "dog"] as const;
const TEAMS = ["red", "blue"] as const;

interface Note {
  _id: string;
  body: string;
}

const notes = {
  search: local.query({
    args: { query: v.string(), team: v.optional(v.string()) },
    handler: async (ctx, { query, team }) =>
      await ctx.db
        .query("notes")
        .withSearchIndex("search_body", (q) =>
          team === undefined ? q.search("body", query) : q.search("body", query).eq("team", team),
        )
        .collect(),
  }),
  page: local.query({
    args: { query: v.string(), paginationOpts: paginationOptsValidator },
    handler: async (ctx, { query, paginationOpts }) =>
      await ctx.db
        .query("notes")
        .withSearchIndex("search_body", (q) => q.search("body", query))
        .paginate(paginationOpts),
  }),
  insert: local.mutation({
    args: { body: v.string(), team: v.optional(v.string()) },
    handler: async (ctx, row) => await ctx.db.insert("notes", row),
  }),
  patch: local.mutation({
    args: { id: v.id("notes"), body: v.string() },
    handler: async (ctx, { id, body }) => {
      await ctx.db.patch(id, { body });
    },
  }),
  remove: local.mutation({
    args: { id: v.id("notes") },
    handler: async (ctx, { id }) => {
      await ctx.db.delete(id);
    },
  }),
  /** Writes, then searches within the same mutation. */
  writeThenSearch: local.mutation({
    args: { body: v.string(), remove: v.optional(v.id("notes")), query: v.string() },
    handler: async (ctx, { body, remove, query }) => {
      await ctx.db.insert("notes", { body });
      if (remove !== undefined) await ctx.db.delete(remove);
      const found = await ctx.db
        .query("notes")
        .withSearchIndex("search_body", (q) => q.search("body", query))
        .collect();
      return found.map((note) => note._id);
    },
  }),
};

class Device {
  readonly rows = new Map<string, { words: string[]; team: string | undefined }>();
  private readonly open = new Set<string>();

  private constructor(readonly runner: LocalRunner) {
    runner.trace.subscribe((span: Span) => {
      if (span.name !== "watch.rerun" && span.name !== "watch.notify") return;
      if (span.end === undefined) this.open.add(span.id);
      else this.open.delete(span.id);
    });
  }

  static async run(body: (device: Device) => Promise<void>): Promise<void> {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("search"));
    try {
      await store.setup(schema.runtime);
      const runner = new LocalRunner({}, store, schema.runtime, {
        localModules: { "local/notes": () => Promise.resolve(notes) },
      });
      await runner.local.ready;
      try {
        await body(new Device(runner));
      } finally {
        runner.close();
      }
    } finally {
      await store.close();
    }
  }

  async settled(): Promise<void> {
    let quiet = 0;
    for (let turn = 0; quiet < 3; turn += 1) {
      if (turn > 10_000) throw new Error(`watches never settled: ${this.open.size} open`);
      await new Promise((resolve) => setTimeout(resolve, 0));
      quiet = this.open.size === 0 ? quiet + 1 : 0;
    }
  }

  /** The ids the laws say match `words` (the last as a prefix) and `team`. */
  matching(words: readonly string[], team: string | undefined): string[] {
    const exact = words.slice(0, -1);
    const prefix = words.at(-1) ?? "";
    return [...this.rows]
      .filter(([, row]) => team === undefined || row.team === team)
      .filter(([, row]) =>
        row.words.some((word) => word.startsWith(prefix) || exact.includes(word)),
      )
      .map(([id]) => id)
      .sort();
  }
}

function words(tc: hegel.TestCase, least: number): string[] {
  const count = tc.draw(gs.integers({ minValue: least, maxValue: 4 }));
  return Array.from({ length: count }, () => tc.draw(gs.sampledFrom(WORDS)));
}

function text(tc: hegel.TestCase, drawn: readonly string[]): string {
  return drawn
    .map((word) => (tc.draw(gs.booleans()) ? word.toUpperCase() : word))
    .join(tc.draw(gs.sampledFrom([" ", ", ", "-", "_"])));
}

describe("a device search", () => {
  test("a search watch holds the model's matches after any drawn writes, and each page chain tiles a fresh run", async () => {
    await hegel.testAsync(async (tc) => {
      await Device.run(async (device) => {
        const query = words(tc, 1);
        if (tc.draw(gs.booleans())) {
          const last = query.pop() ?? "a";
          query.push(last.slice(0, tc.draw(gs.integers({ minValue: 1, maxValue: last.length }))));
        }
        const team = tc.draw(gs.booleans()) ? tc.draw(gs.sampledFrom(TEAMS)) : undefined;
        const args = { query: text(tc, query), ...(team === undefined ? {} : { team }) };
        let watched: Note[] | undefined;
        const stop = device.runner.watch(notes.search, args, (value) => {
          watched = value as Note[];
        });
        try {
          const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 10 }));
          for (let at = 0; at < steps; at += 1) {
            const ids = [...device.rows.keys()];
            const step = tc.draw(gs.sampledFrom(["insert", "insert", "patch", "remove"] as const));
            const id =
              ids.length === 0
                ? undefined
                : ids[tc.draw(gs.integers({ minValue: 0, maxValue: ids.length - 1 }))];
            if (step === "patch" && id !== undefined) {
              const drawn = words(tc, 0);
              await device.runner.mutation(notes.patch, { id, body: text(tc, drawn) });
              const held = device.rows.get(id);
              device.rows.set(id, { words: drawn, team: held?.team });
            } else if (step === "remove" && id !== undefined) {
              await device.runner.mutation(notes.remove, { id });
              device.rows.delete(id);
            } else {
              const drawn = words(tc, 0);
              const rowTeam = tc.draw(gs.booleans()) ? tc.draw(gs.sampledFrom(TEAMS)) : undefined;
              const inserted = await device.runner.mutation(notes.insert, {
                body: text(tc, drawn),
                ...(rowTeam === undefined ? {} : { team: rowTeam }),
              });
              device.rows.set(inserted as string, { words: drawn, team: rowTeam });
            }
            await device.settled();
            const fresh = (await device.runner.query(notes.search, args)) as Note[];
            expect(watched?.map((note) => note._id)).toEqual(fresh.map((note) => note._id));
            expect(fresh.map((note) => note._id).sort()).toEqual(device.matching(query, team));
          }
          const whole = (await device.runner.query(notes.page, {
            query: args.query,
            paginationOpts: { numItems: 1000, cursor: null },
          })) as PaginationResult<Note>;
          const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
          const chained: string[] = [];
          let cursor: string | null = null;
          for (let page = 0; page < 100; page += 1) {
            const result = (await device.runner.query(notes.page, {
              query: args.query,
              paginationOpts: { numItems, cursor },
            })) as PaginationResult<Note>;
            chained.push(...result.page.map((note) => note._id));
            if (result.isDone) break;
            cursor = result.continueCursor;
          }
          expect(chained).toEqual(whole.page.map((note) => note._id));
        } finally {
          stop();
        }
      });
    }, settings(60));
  }, 300_000);

  test("a mutation's search reads its own writes as a query run after it commits", async () => {
    await hegel.testAsync(async (tc) => {
      await Device.run(async (device) => {
        for (let at = tc.draw(gs.integers({ minValue: 0, maxValue: 5 })); at > 0; at -= 1) {
          const inserted = await device.runner.mutation(notes.insert, {
            body: text(tc, words(tc, 0)),
          });
          device.rows.set(inserted as string, { words: [], team: undefined });
        }
        const ids = [...device.rows.keys()];
        const remove =
          ids.length > 0 && tc.draw(gs.booleans())
            ? ids[tc.draw(gs.integers({ minValue: 0, maxValue: ids.length - 1 }))]
            : undefined;
        const query = text(tc, words(tc, 1));
        const staged = (await device.runner.mutation(notes.writeThenSearch, {
          body: text(tc, words(tc, 0)),
          query,
          ...(remove === undefined ? {} : { remove }),
        })) as string[];
        const committed = (await device.runner.query(notes.search, { query })) as Note[];
        expect(staged).toEqual(committed.map((note) => note._id));
      });
    }, settings(60));
  }, 300_000);
});
