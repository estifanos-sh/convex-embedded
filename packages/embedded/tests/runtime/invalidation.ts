import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { CountSpec, ReadSpec } from "../../src/storage/types";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath } from "../testkit/runtime";

/**
 * What a write invalidates, over drawn histories of queries and writes on one native store: every
 * read the store's cache answers equals the artifact's own read of the same spec, and every open
 * watch holds its query's fresh value once the write settles, having rerun only if the write
 * touched its channel (or, for a point watch, its row).
 */

const CHANNELS = ["a", "b", "c"] as const;

const schema = defineEmbeddedSchema({
  messages: localTable({ channel: v.string(), rank: v.number(), title: v.string() })
    .index("by_channel", ["channel"])
    .index("by_channel_rank", ["channel", "rank"]),
});
const local = defineLocal(schema);

const ran = new Map<string, number>();
function record(args: unknown): void {
  const key = JSON.stringify(args);
  ran.set(key, (ran.get(key) ?? 0) + 1);
}

const edit = v.object({
  kind: v.union(v.literal("insert"), v.literal("patch"), v.literal("remove")),
  id: v.optional(v.id("messages")),
  channel: v.string(),
  rank: v.number(),
});

const messages = {
  list: local.query({
    args: { channel: v.string() },
    handler: async (ctx, args) => {
      record(args);
      return await ctx.db
        .query("messages")
        .withIndex("by_channel", (q) => q.eq("channel", args.channel))
        .collect();
    },
  }),
  top: local.query({
    args: { channel: v.string(), above: v.number(), take: v.number() },
    handler: async (ctx, args) => {
      record(args);
      return await ctx.db
        .query("messages")
        .withIndex("by_channel_rank", (q) => q.eq("channel", args.channel).gt("rank", args.above))
        .order("desc")
        .take(args.take);
    },
  }),
  page: local.query({
    args: {
      channel: v.string(),
      numItems: v.number(),
      pages: v.number(),
      ends: v.optional(v.array(v.union(v.string(), v.null()))),
    },
    handler: async (ctx, { ends, ...args }) => {
      record(args);
      const out = [];
      let cursor: string | null = null;
      for (let at = 0; at < args.pages; at += 1) {
        const endCursor = ends?.[at] ?? undefined;
        const { page, isDone, continueCursor } = await ctx.db
          .query("messages")
          .withIndex("by_channel_rank", (q) => q.eq("channel", args.channel))
          .paginate({ numItems: args.numItems, cursor, ...(endCursor ? { endCursor } : {}) });
        out.push({ page, isDone, continueCursor });
        if (isDone) break;
        cursor = continueCursor;
      }
      return out;
    },
  }),
  get: local.query({
    args: { id: v.id("messages") },
    handler: async (ctx, args) => {
      record(args);
      return await ctx.db.get(args.id);
    },
  }),
  all: local.query({
    args: {},
    handler: async (ctx) => {
      record({});
      return await ctx.db.query("messages").collect();
    },
  }),
  write: local.mutation({
    args: { edits: v.array(edit) },
    handler: async (ctx, { edits }) => {
      const inserted = [];
      for (const each of edits) {
        const { channel, rank } = each;
        if (each.kind === "insert") {
          inserted.push(await ctx.db.insert("messages", { channel, rank, title: `${rank}` }));
        } else if (each.id !== undefined && (await ctx.db.get(each.id)) !== null) {
          if (each.kind === "patch") await ctx.db.patch(each.id, { channel, rank });
          else await ctx.db.delete(each.id);
        }
      }
      return inserted;
    },
  }),
};

type Read =
  | { fn: "list"; args: { channel: string } }
  | { fn: "top"; args: { channel: string; above: number; take: number } }
  | {
      fn: "page";
      args: { channel: string; numItems: number; pages: number; ends?: (string | null)[] };
    }
  | { fn: "get"; args: { id: string } }
  | { fn: "all"; args: Record<string, never> };

interface Watched {
  read: Read;
  value: unknown;
  /** The end each page's first answer that was not done fixed, by page. */
  ends: (string | null)[];
  stop: () => void;
}

type Edit = { kind: "insert" | "patch" | "remove"; id?: string; channel: string; rank: number };

class History {
  readonly ids: string[] = [];
  readonly pages = new Map<string, ReadSpec>();
  readonly counts = new Map<string, CountSpec>();
  readonly docs = new Set<string>();
  private readonly spans = new Set<string>();

  private constructor(
    readonly tc: hegel.TestCase,
    readonly store: Store<NativeStore>,
    readonly runner: LocalRunner,
  ) {
    runner.trace.subscribe((span: Span) => {
      if (span.name !== "watch.rerun") return;
      if (span.end === undefined) this.spans.add(span.id);
      else this.spans.delete(span.id);
    });
    const { page, count } = store.doc;
    const read = page.read.bind(page);
    page.read = (spec) => {
      this.pages.set(JSON.stringify(spec, bigints), spec);
      return read(spec);
    };
    const total = count.read.bind(count);
    count.read = (spec) => {
      this.counts.set(JSON.stringify(spec, bigints), spec);
      return total(spec);
    };
  }

  static async run(tc: hegel.TestCase, body: (history: History) => Promise<void>): Promise<void> {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("invalidation"));
    try {
      await store.setup(schema.runtime);
      const runner = new LocalRunner({}, store, schema.runtime, {
        localModules: { "local/messages": () => Promise.resolve(messages) },
      });
      await runner.local.ready;
      try {
        await body(new History(tc, store, runner));
      } finally {
        runner.close();
      }
    } finally {
      await store.close();
    }
  }

  draw(most: number): number {
    return this.tc.draw(gs.integers({ minValue: 0, maxValue: most }));
  }

  channel(): string {
    return this.tc.draw(gs.sampledFrom(CHANNELS));
  }

  read(): Read {
    const kinds = this.ids.length === 0 ? (["list", "top", "page", "all"] as const) : undefined;
    const fn = this.tc.draw(
      gs.sampledFrom(kinds ?? (["list", "top", "page", "all", "get"] as const)),
    );
    const channel = this.channel();
    switch (fn) {
      case "list":
        return { fn, args: { channel } };
      case "top":
        return { fn, args: { channel, above: this.draw(6) - 1, take: this.draw(4) + 1 } };
      case "page":
        return { fn, args: { channel, numItems: this.draw(3) + 1, pages: this.draw(3) + 1 } };
      case "all":
        return { fn, args: {} };
      case "get":
        return { fn, args: { id: this.ids[this.draw(this.ids.length - 1)] ?? "" } };
    }
  }

  edits(): Edit[] {
    return Array.from({ length: this.draw(2) + 1 }, () => {
      const kind =
        this.ids.length === 0
          ? "insert"
          : this.tc.draw(gs.sampledFrom(["insert", "patch", "remove"] as const));
      const id = kind === "insert" ? undefined : this.ids[this.draw(this.ids.length - 1)];
      return {
        kind,
        ...(id === undefined ? {} : { id }),
        channel: this.channel(),
        rank: this.draw(5),
      };
    });
  }

  async query(read: Read): Promise<unknown> {
    return await this.runner.query(messages[read.fn], read.args);
  }

  async write(edits: Edit[]): Promise<void> {
    const inserted = await this.runner.mutation(messages.write, { edits });
    if (Array.isArray(inserted)) for (const id of inserted) this.ids.push(String(id));
    for (const each of edits) if (each.id !== undefined) this.docs.add(each.id);
  }

  async rows(): Promise<Map<string, Placed>> {
    const all = await this.store.binding.doc.page.read({ table: "messages", order: "asc" });
    return new Map(
      all.docs.map((doc) => [String(doc._id), { channel: String(doc.channel), rank: doc.rank }]),
    );
  }

  async settled(): Promise<void> {
    let quiet = 0;
    for (let turn = 0; quiet < 3; turn += 1) {
      if (turn > 10_000) throw new Error(`watches never settled: ${this.spans.size} reruns open`);
      await new Promise((resolve) => setTimeout(resolve, 0));
      quiet = this.spans.size === 0 ? quiet + 1 : 0;
    }
  }

  async cached(): Promise<void> {
    const fresh = this.store.binding.doc;
    for (const spec of this.pages.values()) {
      const [held, read] = await Promise.all([
        this.store.doc.page.read(spec),
        fresh.page.read(spec),
      ]);
      expect({ cursor: held.cursor, docs: held.docs }, JSON.stringify(spec, bigints)).toEqual({
        cursor: read.cursor,
        docs: read.docs,
      });
    }
    for (const spec of this.counts.values()) {
      expect(await this.store.doc.count.read(spec)).toEqual(await fresh.count.read(spec));
    }
    for (const id of this.docs) {
      const held = await this.store.doc.read("messages", id);
      const read = (await fresh.page.read({ table: "messages", order: "asc" })).docs.find(
        (doc) => doc._id === id,
      );
      expect(held ?? null).toEqual(read ?? null);
    }
  }
}

function bigints(_key: string, value: unknown): unknown {
  return typeof value === "bigint" ? `${value}n` : value;
}

interface Placed {
  channel: string;
  rank: unknown;
}

function touches(
  read: Read,
  edits: readonly Edit[],
  before: Map<string, Placed>,
  after: Map<string, Placed>,
): boolean {
  const moved = new Set<string>();
  for (const each of edits) if (each.id !== undefined && before.has(each.id)) moved.add(each.id);
  for (const id of after.keys()) if (!before.has(id)) moved.add(id);
  if (read.fn === "all") return moved.size > 0;
  if (read.fn === "get") return moved.has(read.args.id);
  for (const id of moved) {
    const channel = read.args.channel;
    if (before.get(id)?.channel === channel || after.get(id)?.channel === channel) return true;
  }
  return false;
}

describe("a write invalidates exactly what it can change", () => {
  test("every read the cache answers equals the artifact's fresh read of the same spec, after any drawn history of reads and writes", async () => {
    await hegel.testAsync(
      (tc) =>
        History.run(tc, async (history) => {
          const steps = history.draw(12) + 1;
          for (let step = 0; step < steps; step += 1) {
            if (history.draw(1) === 0) {
              await history.write(history.edits());
              await history.cached();
            } else {
              const read = history.read();
              expect(await history.query(read)).toEqual(await history.query(read));
            }
          }
          await history.cached();
        }),
      settings(300),
    );
  }, 300_000);

  test("every open watch holds its query's fresh value once a drawn write settles, and reran only if the write wrote a row of its channel or its row", async () => {
    await hegel.testAsync(
      (tc) =>
        History.run(tc, async (history) => {
          const seeds = history.edits().map((each) => ({ ...each, kind: "insert" as const }));
          await history.write([
            ...seeds,
            ...seeds.map((each) => ({ ...each, rank: each.rank + 1 })),
          ]);
          const watches: Watched[] = [];
          const count = history.draw(5) + 1;
          for (let at = 0; at < count; at += 1) {
            const read = history.read();
            const watch: Watched = { read, value: undefined, ends: [], stop: () => undefined };
            watch.stop = history.runner.watch(messages[read.fn], read.args, (value) => {
              watch.value = value;
              if (read.fn !== "page" || !Array.isArray(value)) return;
              for (const [index, page] of value.entries()) {
                if (page.isDone === false) watch.ends[index] ??= page.continueCursor;
              }
            });
            watches.push(watch);
          }
          await history.settled();
          const writes = history.draw(4) + 1;
          for (let at = 0; at < writes; at += 1) {
            const before = await history.rows();
            ran.clear();
            const edits = history.edits();
            await history.write(edits);
            await history.settled();
            const after = await history.rows();
            const reran = new Set(ran.keys());
            ran.clear();
            for (const watch of watches) {
              const key = JSON.stringify(watch.read.args);
              // A page watch reads each page to the end its first answer that was not done fixed.
              const fresh = await history.query(
                watch.read.fn === "page"
                  ? {
                      fn: "page",
                      args: {
                        ...watch.read.args,
                        ends: Array.from(watch.ends, (end) => end ?? null),
                      },
                    }
                  : watch.read,
              );
              expect(watch.value, `${watch.read.fn} ${key}`).toEqual(fresh);
              if (reran.has(key)) {
                expect(
                  watches.some(
                    (each) =>
                      JSON.stringify(each.read.args) === key &&
                      touches(each.read, edits, before, after),
                  ),
                  `${watch.read.fn} ${key} reran for a write that wrote none of its rows`,
                ).toBe(true);
              }
            }
          }
          for (const watch of watches) watch.stop();
        }),
      settings(300),
    );
  }, 300_000);
});
