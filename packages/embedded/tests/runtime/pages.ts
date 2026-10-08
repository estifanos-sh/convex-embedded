import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import {
  defineSchema,
  defineTable,
  paginationOptsValidator,
  type DataModelFromSchemaDefinition,
  type PaginationResult,
} from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { defineLocal } from "../../src/local/internal";
import { PageCursor } from "../../src/runtime/query";
import { consumeRemoteTick } from "../../src/runtime/rev";
import { LocalRunner } from "../../src/runtime/runner";
import type { Span } from "../../src/runtime/trace";
import { defineEmbeddedSchema, localTable } from "../../src/schema/define";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import type { ChangedRow } from "../../src/storage/types";
import { emptyRemoteTick } from "../testkit/fake/remote";
import { defineFunctions } from "../testkit/functions";
import { hostedIdNamed, localIdForKey } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { entry, RetainedResultStore } from "../testkit/result";
import { orderedRows } from "../testkit/storage";
import { nextUpdate, settled, temporaryPath, until } from "../testkit/runtime";
import { Scaling } from "../testkit/scaling";
import { embedded } from "../testkit/schema";

/**
 * A page watch reads the way Convex's server reads a paginated query it holds: its first complete
 * answer fixes the page's end, and every later run of the watch reads from the page's start to
 * that end, however many rows a write put before it. A page not done ends at its
 * `continueCursor`; a done page ends at the end of the range and grows with every row written
 * past its start, as Convex's last page does. Pages chained by `continueCursor`, as
 * `usePaginatedQuery` chains them, therefore always tile a prefix of the range: no row falls
 * between two pages and none shows on both, whatever is written into them.
 *
 * An answer the store gave before the deployment's copy of the page reached the device is not
 * complete: a done one pins nothing. While the device is connected such an answer is withheld and
 * the page reads as loading; while it is offline, the store's answer stands.
 *
 * Every cursor the application sees is the device's. A page answered from the deployment's copy
 * carries the device cursor of its end (the range's end once done, or the cursor just past its
 * last row), never the deployment's own, so the next page chained from it runs on the device and
 * is sent to the deployment as the boundary row it names; the device's pin is sent with the page,
 * and the deployment's page ends there too.
 */

const schema = defineEmbeddedSchema({
  messages: localTable({ channel: v.string(), rank: v.number() }).index("by_channel_rank", [
    "channel",
    "rank",
  ]),
});
const local = defineLocal(schema);

interface Row {
  _id: string;
  rank: number;
}

const messages = {
  page: local.query({
    args: { channel: v.string(), desc: v.boolean(), paginationOpts: paginationOptsValidator },
    handler: async (ctx, { channel, desc, paginationOpts }) =>
      await ctx.db
        .query("messages")
        .withIndex("by_channel_rank", (q) => q.eq("channel", channel))
        .order(desc ? "desc" : "asc")
        .paginate(paginationOpts),
  }),
  insert: local.mutation({
    args: { channel: v.string(), ranks: v.array(v.number()) },
    handler: async (ctx, { channel, ranks }) => {
      const ids = [];
      for (const rank of ranks) ids.push(await ctx.db.insert("messages", { channel, rank }));
      return ids;
    },
  }),
  move: local.mutation({
    args: { id: v.id("messages"), rank: v.number() },
    handler: async (ctx, { id, rank }) => {
      await ctx.db.patch(id, { rank });
    },
  }),
  remove: local.mutation({
    args: { id: v.id("messages") },
    handler: async (ctx, { id }) => {
      await ctx.db.delete(id);
    },
  }),
};

/** A row's place in the index: its rank, then the order it was inserted in. */
type Key = readonly [rank: number, seq: number];

/** One page watch of the chain, and what the model says it holds. */
class Watched {
  result: PaginationResult<Row> | undefined;
  /** The cursor the page's first answer ended at. */
  cursor: string | undefined;
  /** Where the model pinned the page's end: the end of the range once it answered done. */
  end: Key | "end" | undefined;
  stop: () => void = () => undefined;

  constructor(readonly start: Key | "end" | undefined) {}
}

/**
 * A device reading one channel page by page, beside a model of the ordered channel: rows by id
 * with their keys, and the pages with the start and end the model gives each.
 */
class Chain {
  readonly pages: Watched[] = [];
  readonly rows = new Map<string, Key>();
  private seq = 0;
  private readonly open = new Set<string>();

  private constructor(
    readonly runner: LocalRunner,
    readonly store: Store<NativeStore>,
    readonly desc: boolean,
    readonly numItems: number,
  ) {
    runner.trace.subscribe((span: Span) => {
      if (span.name !== "watch.rerun" && span.name !== "watch.notify") return;
      if (span.end === undefined) this.open.add(span.id);
      else this.open.delete(span.id);
    });
  }

  static async run(
    desc: boolean,
    numItems: number,
    body: (chain: Chain) => Promise<void>,
  ): Promise<void> {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("pages"));
    try {
      await store.setup(schema.runtime);
      const runner = new LocalRunner({}, store, schema.runtime, {
        localModules: { "local/messages": () => Promise.resolve(messages) },
      });
      await runner.local.ready;
      const chain = new Chain(runner, store, desc, numItems);
      try {
        await body(chain);
      } finally {
        chain.reset();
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

  async insert(ranks: number[]): Promise<void> {
    const ids = await this.runner.mutation(messages.insert, { channel: "c", ranks });
    for (const [index, id] of (ids as string[]).entries()) {
      this.rows.set(id, [ranks[index] ?? 0, (this.seq += 1)]);
    }
  }

  async move(id: string, rank: number): Promise<void> {
    await this.runner.mutation(messages.move, { id, rank });
    this.rows.set(id, [rank, this.rows.get(id)?.[1] ?? 0]);
  }

  async remove(id: string): Promise<void> {
    await this.runner.mutation(messages.remove, { id });
    this.rows.delete(id);
  }

  /** Opens the page after the last one from the cursor that one answered, as a scroll does. */
  more(): void {
    const last = this.pages.at(-1);
    if (last !== undefined && (last.result === undefined || last.result.isDone)) return;
    const cursor = last?.result?.continueCursor ?? null;
    const page = new Watched(last?.end);
    page.stop = this.runner.watch(
      messages.page,
      { channel: "c", desc: this.desc, paginationOpts: { cursor, numItems: this.numItems } },
      (value) => {
        page.result = value as PaginationResult<Row>;
        page.cursor ??= page.result.continueCursor;
      },
    );
    this.pages.push(page);
  }

  /** Closes every page, as a list that leaves the screen does. */
  reset(): void {
    for (const page of this.pages) page.stop();
    this.pages.length = 0;
  }

  /** The order of `a` against `b` in the index as the chain reads it. */
  private compare(a: Key, b: Key): number {
    const order = a[0] - b[0] || a[1] - b[1];
    return this.desc ? -order : order;
  }

  /** What the model says each page holds, pinning each page that answers not done. */
  private expected(): Array<{ ids: string[]; isDone: boolean }> {
    const ordered = [...this.rows].sort(([, a], [, b]) => this.compare(a, b));
    return this.pages.map((page) => {
      const { start, end } = page;
      const after =
        start === "end"
          ? []
          : ordered.filter(([, key]) => start === undefined || this.compare(key, start) > 0);
      if (end === "end") return { ids: after.map(([id]) => id), isDone: true };
      if (end !== undefined) {
        return {
          ids: after.filter(([, key]) => this.compare(key, end) <= 0).map(([id]) => id),
          isDone: false,
        };
      }
      const held = after.slice(0, this.numItems);
      const isDone = after.length < this.numItems;
      page.end = isDone ? "end" : held.at(-1)?.[1];
      return { ids: held.map(([id]) => id), isDone };
    });
  }

  /** Every page holds what the model says, and keeps the end its first answer fixed. */
  holds(): void {
    const expected = this.expected();
    for (const [index, page] of this.pages.entries()) {
      expect(
        { ids: page.result?.page.map((row) => row._id), isDone: page.result?.isDone },
        `page ${index}`,
      ).toEqual(expected[index]);
      if (page.cursor !== undefined)
        expect(page.result?.continueCursor, `page ${index} end`).toBe(page.cursor);
    }
  }
}

describe("a page watch pins its end", () => {
  test("pages chained by continueCursor hold the model's rows between their starts and pinned ends, after any drawn writes, page loads and closes", async () => {
    await hegel.testAsync(async (tc) => {
      const draw = (most: number) => tc.draw(gs.integers({ minValue: 0, maxValue: most }));
      await Chain.run(tc.draw(gs.booleans()), draw(3) + 1, async (chain) => {
        await chain.insert(Array.from({ length: draw(12) }, () => draw(20)));
        chain.more();
        await chain.settled();
        chain.holds();
        const steps = draw(12) + 1;
        for (let at = 0; at < steps; at += 1) {
          const ids = [...chain.rows.keys()];
          const id = ids[draw(Math.max(ids.length - 1, 0))];
          const step = tc.draw(
            gs.sampledFrom(["insert", "move", "remove", "more", "more", "reset"] as const),
          );
          if (step === "insert")
            await chain.insert(Array.from({ length: draw(2) + 1 }, () => draw(20)));
          else if (step === "move" && id !== undefined) await chain.move(id, draw(20));
          else if (step === "remove" && id !== undefined) await chain.remove(id);
          else if (step === "more") chain.more();
          else if (step === "reset") {
            chain.reset();
            chain.more();
          }
          await chain.settled();
          chain.holds();
        }
      });
    }, settings(100));
  }, 300_000);

  // Shrunk from the property above: the row a page's cursor names moved past it, onto the next
  // page, which a check of the row's id against the cursor's had hidden.
  test("a row moved past the cursor the next page starts at shows on that page", async () => {
    await Chain.run(false, 2, async (chain) => {
      await chain.insert([10, 20, 30, 40]);
      chain.more();
      await chain.settled();
      chain.holds();
      chain.more();
      await chain.settled();
      chain.holds();
      const moved = chain.pages[0]?.result?.page.at(-1)?._id ?? "";
      await chain.move(moved, 35);
      await chain.settled();
      chain.holds();
    });
  });
});

describe("a pinned page read costs what it returns", () => {
  /** Rows the re-run of a pinned first page reads after a drawn insert into it, at `size` rows. */
  async function reread(size: number, numItems: number, rank: number): Promise<number> {
    let read = 0;
    await Chain.run(false, numItems, async (chain) => {
      await chain.insert(Array.from({ length: size }, (_, at) => 2 * at + 2));
      chain.more();
      await chain.settled();
      chain.holds();
      const { page } = chain.store.doc;
      const inner = page.read.bind(page);
      page.read = async (spec) => {
        const answered = await inner(spec);
        read += answered.docs.length;
        return answered;
      };
      await chain.insert([rank]);
      await chain.settled();
      page.read = inner;
      chain.holds();
    });
    return read;
  }

  test("a re-run of a pinned page reads the same rows whatever the range, for a drawn page and insert, as it scales", async () => {
    const scaling = new Scaling([Scaling.constant("rows", 50, 100)]);
    await hegel.testAsync(async (tc) => {
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 16 }));
      const rank = 2 * tc.draw(gs.integers({ minValue: 0, maxValue: numItems })) + 1;
      await scaling.check(tc, async (shape) => {
        const read = await reread(shape["rows"] ?? 0, numItems, rank);
        // A store read asks at least 16 rows, and each later one twice the last.
        expect(read).toBeLessThanOrEqual(Math.max(16, 4 * (numItems + 1)));
        return { read };
      });
    }, settings(8));
  }, 300_000);
});

const hostedSchema = defineSchema({
  messages: defineTable({ channel: v.string(), rank: v.number() }).index("by_channel_rank", [
    "channel",
    "rank",
  ]),
});
type Hosted = DataModelFromSchemaDefinition<typeof hostedSchema>;
const hostedRuntime = embedded(hostedSchema).runtime;
const { query } = defineFunctions<Hosted>().replicated;
const served = {
  page: query({
    args: { channel: v.string(), paginationOpts: paginationOptsValidator },
    handler: async (ctx, { channel, paginationOpts }) =>
      await ctx.db
        .query("messages")
        .withIndex("by_channel_rank", (q) => q.eq("channel", channel))
        .paginate(paginationOpts),
  }),
};

/**
 * A device whose first page answered over the drawn rows it held then, which then took up every
 * row of the channel and the deployment's copy of the page: its first `length` rows, done or not,
 * under a deployment cursor.
 */
class Served {
  readonly store = new RetainedResultStore(hostedRuntime, true);
  readonly runner = new LocalRunner({ served }, this.store, hostedRuntime, { remote: true });
  readonly ids: string[] = [];
  readonly updates: PaginationResult<Row>[] = [];
  reads = 0;

  /** Every row the device holds, as a pull that may have moved any of them names them. */
  changed(): ChangedRow[] {
    return [...this.store.docs.keys()].map((id) => ({ table: "messages", id, fields: [] }));
  }

  constructor(
    readonly size: number,
    readonly numItems: number,
  ) {
    const { doc } = this.store;
    const read = doc.read.bind(doc);
    doc.read = (table, id) => {
      this.reads += 1;
      return read(table, id);
    };
    for (let rank = 1; rank <= size; rank += 1)
      this.ids.push(localIdForKey("messages", `m${rank}`));
  }

  static hosted(rank: number): string {
    return hostedIdNamed(`h${rank}`);
  }

  land(rank: number): void {
    const localId = this.ids[rank - 1] ?? "";
    const doc = { _id: localId, _creationTime: rank, channel: "c", rank };
    this.store.docs.set(localId, doc);
    this.store.bases.set(localId, { ...doc, _id: Served.hosted(rank) });
    this.store.ids.set(`messages\0${localId}`, {
      table: "messages",
      localId,
      mapping: "mapped",
      convexId: Served.hosted(rank),
      createdTime: 1,
      updatedTime: 1,
    });
  }

  /** The first answer, over the rows `held` names by rank. */
  async open(held: readonly boolean[]): Promise<PaginationResult<Row>> {
    for (const [index, present] of held.entries()) if (present) this.land(index + 1);
    this.runner.watch(
      "served:page",
      { channel: "c", paginationOpts: { cursor: null, numItems: this.numItems } },
      (value) => this.updates.push(value as PaginationResult<Row>),
    );
    const first = await nextUpdate(this.updates, 0);
    await until(() => this.store.scope !== undefined);
    return first;
  }

  /** Lands every row and the deployment's page, and answers what the watch holds once quiet. */
  async serve(length: number, isDone: boolean): Promise<PaginationResult<Row>> {
    const key = this.store.subscription.resultCacheKey;
    for (let rank = 1; rank <= this.size; rank += 1) this.land(rank);
    const hosted = Array.from({ length }, (_, index) => ({
      _id: Served.hosted(index + 1),
      _creationTime: index + 1,
      channel: "c",
      rank: index + 1,
    }));
    await this.store.result.write(
      entry(key, "served:page", {
        page: hosted,
        isDone,
        continueCursor: "07cf1d80fd4b002295ad",
        pageStatus: null,
        splitCursor: null,
      }),
    );
    this.reads = 0;
    await settled(this.runner.trace, () =>
      consumeRemoteTick(
        {
          ...emptyRemoteTick(),
          changedResults: [key],
          changedRows: this.changed(),
          pullAttempted: 1,
        },
        this.runner,
      ),
    );
    const last = this.updates.at(-1);
    if (last === undefined) throw new Error("the watch never answered");
    return last;
  }
}

describe("a served page carries the device's cursor", () => {
  test("whether the deployment's copy or the device's run answers, a page ends at a device cursor that stays where it was pinned, holds every row up to it, sends that end to the deployment, and chains the next page on either side", async () => {
    await hegel.testAsync(async (tc) => {
      const size = tc.draw(gs.integers({ minValue: 1, maxValue: 12 }));
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
      const held = Array.from({ length: size }, () => tc.draw(gs.booleans()));
      const length = tc.draw(gs.integers({ minValue: 1, maxValue: size }));
      const isDone = length === size && tc.draw(gs.booleans());
      const device = new Served(size, numItems);
      try {
        const first = await device.open(held);
        const present = device.ids.filter((_, index) => held[index]);
        expect(first.page.map((row) => row._id)).toEqual(present.slice(0, numItems));
        const pinned = first.isDone ? undefined : first.continueCursor;
        const page = await device.serve(length, isDone);
        if (pinned !== undefined) expect(page.continueCursor).toBe(pinned);
        const end = PageCursor.decode(page.continueCursor)?.boundary?.rowId;
        const through = end === undefined ? size : device.ids.indexOf(end) + 1;
        const hostedEnd = end === undefined ? null : Served.hosted(through);
        await until(() =>
          device.store.scope?.subscriptions.some(
            ({ cursor, end: sent }) =>
              cursor === undefined &&
              sent !== undefined &&
              (sent.boundary === null ? null : sent.boundary.rowId) === hostedEnd,
          ),
        );
        if (end === undefined) {
          expect(PageCursor.decode(page.continueCursor)?.end).toBe(true);
          expect(page.page.map((row) => row._id)).toEqual(device.ids);
          return;
        }
        expect(through).toBeGreaterThan(0);
        expect(page.page.map((row) => row._id)).toEqual(device.ids.slice(0, through));
        const paginationOpts = { cursor: page.continueCursor, numItems };
        const next = (await device.runner.query("served:page", {
          channel: "c",
          paginationOpts,
        })) as PaginationResult<Row>;
        expect(next.page.map((row) => row._id)).toEqual(
          device.ids.slice(through, through + numItems),
        );
        device.runner.watch("served:page", { channel: "c", paginationOpts }, () => undefined);
        await until(() =>
          device.store.scope?.subscriptions.some(
            (subscription) => subscription.cursor?.boundary.rowId === Served.hosted(through),
          ),
        );
      } finally {
        device.runner.close();
      }
    }, settings(100));
  }, 300_000);

  test("naming a drawn served page's end reads one row whatever the range, as it scales", async () => {
    const scaling = new Scaling([Scaling.constant("rows", 10, 20)]);
    await hegel.testAsync(async (tc) => {
      const length = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
      await scaling.check(tc, async (shape) => {
        const device = new Served(shape["rows"] ?? 0, 4);
        try {
          await device.open([]);
          await device.serve(length, false);
          return { reads: device.reads };
        } finally {
          device.runner.close();
        }
      });
    }, settings(10));
  }, 300_000);
});

/**
 * A device whose rows sync rewrites: a row created offline takes the deployment's creation time
 * once its push applies, so a cursor minted before that names the row at a creation time it no
 * longer has. A cursor stands at its row while the row keeps the values the cursor read there,
 * whatever its creation time became, so pages chained across the rewrite still hold every row
 * once.
 */
class Rewritten {
  readonly store = new RetainedResultStore(hostedRuntime, false);
  readonly runner = new LocalRunner({ served }, this.store, hostedRuntime);
  readonly pages: Array<{ result: PaginationResult<Row> | undefined; cursor: string | undefined }> =
    [];

  constructor(readonly numItems: number) {}

  land(id: string, rank: number, time: number): void {
    this.store.docs.set(id, { _id: id, _creationTime: time, channel: "c", rank });
  }

  async more(): Promise<void> {
    const last = this.pages.at(-1);
    if (last !== undefined && (last.result === undefined || last.result.isDone)) return;
    const page: (typeof this.pages)[number] = { result: undefined, cursor: undefined };
    this.pages.push(page);
    const cursor = last?.result?.continueCursor ?? null;
    await settled(this.runner.trace, () =>
      this.runner.watch(
        "served:page",
        { channel: "c", paginationOpts: { cursor, numItems: this.numItems } },
        (value) => {
          page.result = value as PaginationResult<Row>;
          page.cursor ??= page.result.continueCursor;
        },
      ),
    );
  }

  async rewrite(id: string, rank: number, time: number): Promise<void> {
    await settled(this.runner.trace, () => {
      this.land(id, rank, time);
      this.runner.invalidate(["messages"], "remote");
    });
  }

  /**
   * Every page keeps its end and holds the rows between its start and its end, each cursor
   * standing at the row it names: the row stays on the page the cursor ends, off the page it
   * starts, wherever its creation time moved it.
   */
  holds(): void {
    const ordered = orderedRows(hostedRuntime, this.store.docs.values(), {
      table: "messages",
      index: "by_channel_rank",
      order: "asc",
    });
    const place = (text: string | undefined): number => {
      const id = text === undefined ? undefined : PageCursor.decode(text)?.boundary?.rowId;
      return id === undefined ? ordered.length - 1 : ordered.findIndex((doc) => doc._id === id);
    };
    let from = -1;
    for (const page of this.pages) {
      const cursor = page.result?.continueCursor;
      expect(cursor).toBe(page.cursor);
      const through = page.result?.isDone === true ? ordered.length - 1 : place(cursor);
      expect(page.result?.page.map((row) => row._id)).toEqual(
        ordered.slice(from + 1, through + 1).map((doc) => doc._id),
      );
      from = through;
    }
  }
}

describe("a page chained from a provisional end", () => {
  /**
   * A done answer given before the deployment's copy of its page reached the device ends at the
   * page's provisional end, which stands wherever the page first pins. A page chained from it
   * starts there: at the end of the range while nothing is pinned, and at the pinned end once the
   * first complete answer pins one, re-anchored in place. So whatever order the next page is
   * opened in, the first complete answer lands and rows are written before and after, the chain
   * tiles a prefix of the range, each row on exactly one page.
   */
  test("pages opened from a provisional end, across a drawn order of more, the first complete answer and inserts, hold every row once", async () => {
    await hegel.testAsync(async (tc) => {
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
      const size = tc.draw(gs.integers({ minValue: 1, maxValue: 3 * numItems }));
      const held = tc.draw(gs.integers({ minValue: 0, maxValue: Math.min(size, numItems) - 1 }));
      const inserts = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const mores = tc.draw(gs.integers({ minValue: 1, maxValue: 2 }));
      const events: Array<"more" | "serve" | "insert"> = ["serve"];
      for (let at = 0; at < mores; at += 1)
        events.splice(tc.draw(gs.integers({ minValue: 0, maxValue: events.length })), 0, "more");
      for (let at = 0; at < inserts; at += 1)
        events.splice(tc.draw(gs.integers({ minValue: 0, maxValue: events.length })), 0, "insert");
      const device = new Served(size + inserts, numItems);
      const pages: PaginationResult<Row>[][] = [];
      const open = new Set<string>();
      device.runner.trace.subscribe((span: Span) => {
        if (span.name !== "watch.rerun" && span.name !== "watch.notify") return;
        if (span.end === undefined) open.add(span.id);
        else open.delete(span.id);
      });
      // Every rerun a step started has answered: none is open across a few turns.
      const quiet = async (): Promise<void> => {
        for (let turn = 0; turn < 4; turn += 1) {
          await until(() => open.size === 0);
          await new Promise((resolve) => setTimeout(resolve, 1));
        }
      };
      try {
        for (let rank = 1; rank <= held; rank += 1) device.land(rank);
        const first: PaginationResult<Row>[] = [];
        pages.push(first);
        device.runner.watch(
          "served:page",
          { channel: "c", paginationOpts: { cursor: null, numItems } },
          (value) => first.push(value as PaginationResult<Row>),
        );
        await until(() => first.length > 0);
        await quiet();
        await until(() => device.store.scope !== undefined);
        const key = device.store.subscription.resultCacheKey;
        expect(first.at(-1)?.isDone).toBe(true);
        const landed = new Set<number>();
        for (let rank = 1; rank <= held; rank += 1) landed.add(rank);
        let inserted = size;
        let copied = false;
        let pinnedEnd = false;
        // The deployment's copy of the first page: the rows it holds up to the end the device
        // pinned, or its first page of them while nothing is pinned.
        const hosted = async (): Promise<void> => {
          const ranks = [...landed].sort((a, b) => a - b);
          const answer = first.at(-1);
          const end =
            answer?.isDone === false
              ? PageCursor.decode(answer.continueCursor)?.boundary?.rowId
              : undefined;
          const through = end === undefined ? undefined : device.ids.indexOf(end) + 1;
          const page =
            through !== undefined
              ? ranks.filter((rank) => rank <= through)
              : pinnedEnd
                ? ranks
                : ranks.slice(0, numItems);
          const isDone = through === undefined && page.length === ranks.length;
          await device.store.result.write(
            entry(key, "served:page", {
              page: page.map((rank) => ({
                _id: Served.hosted(rank),
                _creationTime: rank,
                channel: "c",
                rank,
              })),
              isDone,
              continueCursor: "07cf1d80fd4b002295ad",
              pageStatus: null,
              splitCursor: null,
            }),
          );
          pinnedEnd = pinnedEnd || isDone;
          consumeRemoteTick(
            {
              ...emptyRemoteTick(),
              changedResults: [key],
              changedRows: device.changed(),
              pullAttempted: 1,
            },
            device.runner,
          );
          await quiet();
        };
        for (const event of events) {
          if (event === "more") {
            const cursor = pages.at(-1)?.at(-1)?.continueCursor ?? null;
            const answers: PaginationResult<Row>[] = [];
            pages.push(answers);
            device.runner.watch(
              "served:page",
              { channel: "c", paginationOpts: { cursor, numItems } },
              (value) => answers.push(value as PaginationResult<Row>),
            );
            await until(() => answers.length > 0);
            await quiet();
          } else if (event === "insert") {
            inserted += 1;
            device.land(inserted);
            landed.add(inserted);
            if (copied) await hosted();
            else {
              consumeRemoteTick(
                { ...emptyRemoteTick(), changedRows: device.changed(), pullAttempted: 1 },
                device.runner,
              );
              await quiet();
            }
          } else {
            for (let rank = 1; rank <= size; rank += 1) {
              device.land(rank);
              landed.add(rank);
            }
            copied = true;
            await hosted();
          }
        }
        const rows = device.ids.filter((_, index) => landed.has(index + 1));
        const shown = (): string[] =>
          pages.flatMap((answers) => answers.at(-1)?.page.map((row) => row._id) ?? []);
        const tiled = (): boolean => {
          const ids = shown();
          return (
            ids.length === new Set(ids).size &&
            ids.every((id, index) => id === rows[index]) &&
            (pages.at(-1)?.at(-1)?.isDone !== true || ids.length === rows.length)
          );
        };
        // A hang guard only: the pages answer once their reruns settle.
        for (let turns = 0; turns < 200 && !tiled(); turns += 1)
          await new Promise((resolve) => setTimeout(resolve, 1));
        const ids = shown();
        expect(new Set(ids).size, JSON.stringify(ids)).toBe(ids.length);
        expect(ids).toEqual(rows.slice(0, ids.length));
        if (pages.at(-1)?.at(-1)?.isDone === true) expect(ids).toEqual(rows);
      } finally {
        device.runner.close();
      }
    }, settings(100));
  }, 300_000);
});

describe("a cursor stands at its row", () => {
  test("pages chained across drawn creation-time rewrites of their rows, as sync makes them, hold every row once and keep their ends", async () => {
    await hegel.testAsync(async (tc) => {
      const draw = (least: number, most: number) =>
        tc.draw(gs.integers({ minValue: least, maxValue: most }));
      const device = new Rewritten(draw(1, 3));
      const size = draw(1, 10);
      for (let row = 1; row <= size; row += 1)
        device.land(localIdForKey("messages", `m${row}`), draw(0, 3), row);
      try {
        await device.more();
        device.holds();
        const steps = draw(1, 8);
        for (let at = 0; at < steps; at += 1) {
          if (tc.draw(gs.booleans())) await device.more();
          else {
            const ids = [...device.store.docs.values()];
            const row = ids[draw(0, ids.length - 1)];
            if (row !== undefined)
              await device.rewrite(row._id, Number(row.rank), 100 + draw(0, 1_000) / 7);
          }
          device.holds();
        }
      } finally {
        device.runner.close();
      }
    }, settings(100));
  }, 300_000);
});

describe("a page pinned before its watch is hosted", () => {
  /**
   * The hosted page a watch asks for once it becomes remote-scoped, after a done first answer it
   * gave while unscoped over `held` of `size` rows the device holds, as a coordinator's shared
   * watch answers before its first remote subscriber joins.
   */
  async function asked(size: number, held: number, numItems: number, during: boolean) {
    const device = new Served(size, numItems);
    let scoped = false;
    try {
      for (let rank = 1; rank <= held; rank += 1) device.land(rank);
      if (during) {
        // The first remote subscriber joins while the unscoped first run is still reading.
        const { page } = device.store.doc;
        const read = page.read.bind(page);
        page.read = async (spec) => {
          if (!scoped) {
            scoped = true;
            void device.runner.remote.scope.write();
          }
          return await read(spec);
        };
      }
      await settled(device.runner.trace, () =>
        device.runner.watch(
          "served:page",
          { channel: "c", paginationOpts: { cursor: null, numItems } },
          (value) => device.updates.push(value as PaginationResult<Row>),
          undefined,
          { remoteScope: () => scoped },
        ),
      );
      expect(device.updates.at(-1)?.isDone).toBe(true);
      scoped = true;
      await settled(device.runner.trace, () => device.runner.invalidate(["messages"], "remote"));
      await until(() => device.store.scope !== undefined);
      return device.store.subscription;
    } finally {
      device.runner.close();
    }
  }

  test("a done answer given while no hosted copy existed pins nothing, so the page asks its count", async () => {
    await hegel.testAsync(async (tc) => {
      const numItems = tc.draw(gs.integers({ minValue: 2, maxValue: 8 }));
      const held = tc.draw(gs.integers({ minValue: 0, maxValue: numItems - 1 }));
      const during = tc.draw(gs.booleans());
      const size = tc.draw(gs.integers({ minValue: 10, maxValue: 100 })) * numItems;
      const subscription = await asked(size, held, numItems, during);
      expect(subscription.end).toBeUndefined();
      expect(subscription.args).toMatchObject({ paginationOpts: { numItems } });
    }, settings(20));
  }, 300_000);
});

describe("chained pages keep their own hosted results", () => {
  test("every page of a drawn chain forms a hosted result of its own, whatever the chain's length", async () => {
    await hegel.testAsync(async (tc) => {
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
      const pages = tc.draw(gs.integers({ minValue: 2, maxValue: 4 }));
      const device = new Served(numItems * (pages + 1), numItems);
      try {
        for (let rank = 1; rank <= device.size; rank += 1) device.land(rank);
        let cursor: string | null = null;
        for (let at = 0; at < pages; at += 1) {
          const answers: PaginationResult<Row>[] = [];
          await settled(device.runner.trace, () =>
            device.runner.watch(
              "served:page",
              { channel: "c", paginationOpts: { cursor, numItems } },
              (value) => answers.push(value as PaginationResult<Row>),
            ),
          );
          const answer = answers.at(-1);
          if (answer === undefined) throw new Error("the page never answered");
          cursor = answer.continueCursor;
        }
        await until(() => (device.store.scope?.subscriptions.length ?? 0) === pages);
        const keys = new Set(device.store.scope?.subscriptions.map((s) => s.resultCacheKey));
        expect(keys.size).toBe(pages);
      } finally {
        device.runner.close();
      }
    }, settings(10));
  }, 300_000);
});

describe("a connected device shows the deployment's pages", () => {
  /**
   * Law: while the device is connected, a paginated watch answers only from the deployment's copy
   * of its page, loading until it lands; while it is offline, it answers from the store. Pages
   * opened over a drawn subset of the rows the device holds, chained as `usePaginatedQuery`
   * chains them, then the deployment's copies landing in a drawn order with drawn connectivity
   * flips between: read as `usePaginatedQuery` reads them, up to the first page still loading,
   * the list is a gapless prefix of the deployment's rows while connected, and the store's rows in
   * order while offline, never a mixture.
   */
  test("pages read up to the first loading one are the deployment's prefix while connected and the store's while offline, across drawn arrivals and flips", async () => {
    await hegel.testAsync(async (tc) => {
      // Hosted ids are named by rank, padded: nine rows keep every name distinct.
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 2 }));
      const count = tc.draw(gs.integers({ minValue: 2, maxValue: 3 }));
      const size = numItems * count + tc.draw(gs.integers({ minValue: 0, maxValue: numItems }));
      const device = new Served(size, numItems);
      const held = new Set<number>();
      for (let rank = 1; rank <= size; rank += 1) {
        if (!tc.draw(gs.booleans())) continue;
        device.land(rank);
        held.add(rank);
      }
      const pages: Array<Array<PaginationResult<Row> | undefined>> = [];
      try {
        // Opened offline, each from the cursor the page before it continued at.
        for (let at = 0; at < count; at += 1) {
          const previous = pages.at(-1)?.at(-1);
          if (at > 0 && (previous === undefined || previous.isDone)) break;
          const answers: Array<PaginationResult<Row> | undefined> = [];
          pages.push(answers);
          await settled(device.runner.trace, () =>
            device.runner.watch(
              "served:page",
              {
                channel: "c",
                paginationOpts: { cursor: previous?.continueCursor ?? null, numItems },
              },
              (value) => answers.push(value as PaginationResult<Row> | undefined),
            ),
          );
        }
        await until(() => (device.store.scope?.subscriptions.length ?? 0) === pages.length);
        // Each page's hosted subscription, in the order the pages chain: by the row each starts past.
        const start = (each: { cursor?: { boundary?: { rowId: string } } | null }): number => {
          const row = each.cursor?.boundary?.rowId;
          if (row === undefined) return 0;
          return (
            Array.from({ length: size }, (_, at) => at + 1).find(
              (rank) => Served.hosted(rank) === row,
            ) ?? size
          );
        };
        const keys = [...(device.store.scope?.subscriptions ?? [])]
          .sort((left, right) => start(left) - start(right))
          .map((each) => each.resultCacheKey);
        const arrivals: number[] = [];
        for (let index = 0; index < pages.length; index += 1)
          arrivals.splice(tc.draw(gs.integers({ minValue: 0, maxValue: index })), 0, index);
        let connected = false;
        const landed = new Set<number>();
        /** The ranks the deployment's copy of page `index` holds: those up to its pinned end. */
        const span = (index: number): number[] => {
          const end = (page: number): number => {
            if (page < 0) return 0;
            const answer = pages[page]?.findLast((each) => each !== undefined);
            const row = PageCursor.decode(answer?.continueCursor ?? "")?.boundary?.rowId;
            return answer?.isDone !== false || row === undefined
              ? size
              : device.ids.indexOf(row) + 1;
          };
          return Array.from({ length: size }, (_, at) => at + 1).filter(
            (rank) => rank > end(index - 1) && rank <= end(index),
          );
        };
        const shown = (): string[] => {
          const ids: string[] = [];
          for (const answers of pages) {
            const answer = answers.at(-1);
            if (answer === undefined) break;
            ids.push(...answer.page.map((row) => row._id));
          }
          return ids;
        };
        const check = (): void => {
          const truth = connected
            ? device.ids
            : device.ids.filter((_, index) => held.has(index + 1) || landed.has(index + 1));
          const ids = shown();
          expect(ids, JSON.stringify({ connected, ids })).toEqual(truth.slice(0, ids.length));
        };
        const flip = async (): Promise<void> => {
          connected = !connected;
          await settled(device.runner.trace, () => device.runner.remote.connected?.(connected));
          check();
        };
        for (const index of arrivals) {
          if (tc.draw(gs.booleans())) await flip();
          const ranks = span(index);
          for (const rank of ranks) {
            device.land(rank);
            landed.add(rank);
          }
          const key = keys[index] ?? "";
          await device.store.result.write(
            entry(key, "served:page", {
              page: ranks.map((rank) => ({
                _id: Served.hosted(rank),
                _creationTime: rank,
                channel: "c",
                rank,
              })),
              isDone: index === pages.length - 1,
              continueCursor: "07cf1d80fd4b002295ad",
              pageStatus: null,
              splitCursor: null,
            }),
          );
          await settled(device.runner.trace, () =>
            consumeRemoteTick(
              {
                ...emptyRemoteTick(),
                changedResults: [key],
                changedRows: device.changed(),
                pullAttempted: 1,
              },
              device.runner,
            ),
          );
          check();
        }
        if (!connected) await flip();
      } finally {
        device.runner.close();
      }
    }, settings(60));
  }, 600_000);
});
