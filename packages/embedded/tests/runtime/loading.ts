import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { defineSchema, defineTable, type DataModelFromSchemaDefinition } from "convex/server";
import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { consumeRemoteTick } from "../../src/runtime/rev";
import { LocalRunner } from "../../src/runtime/runner";
import type { OnUpdateCallback } from "../../src/runtime/watch";
import { emptyRemoteTick } from "../testkit/fake/remote";
import { defineFunctions } from "../testkit/functions";
import { hostedIdNamed, localIdForKey } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { entry, RetainedResultStore } from "../testkit/result";
import { until } from "../testkit/runtime";
import { embedded } from "../testkit/schema";

const schema = defineSchema({
  messages: defineTable({ channel: v.string(), rank: v.number() }).index("by_channel_rank", [
    "channel",
    "rank",
  ]),
});
const runtime = embedded(schema).runtime;
const { query } = defineFunctions<DataModelFromSchemaDefinition<typeof schema>>().replicated;
const loading = {
  all: query({
    args: { channel: v.string() },
    handler: async (ctx, { channel }) =>
      await ctx.db
        .query("messages")
        .withIndex("by_channel_rank", (q) => q.eq("channel", channel))
        .collect(),
  }),
};

interface Row {
  _id: string;
  rank: number;
}

/** A store whose replication attaches when the device's remote starts, as a reopened one's does. */
class Attaching extends RetainedResultStore {
  attached = false;

  override get remote(): RetainedResultStore["remote"] {
    return this.attached ? super.remote : undefined;
  }
}

/**
 * A device watching one channel beside a deployment that holds `truth`: the rows its store holds,
 * landed by the copies the deployment's pages deliver, and dropped when the device releases them.
 */
class Device {
  readonly store = new Attaching(runtime, true);
  runner = this.open();
  readonly answers: Array<Row[] | undefined> = [];
  /** The ranks the deployment's copy last delivered. */
  private landed: number[] = [];

  /** The deployment's copy the store holds: what last landed, while its retained result is kept. */
  get copy(): number[] | undefined {
    return this.key !== undefined && this.store.results.has(this.key) ? this.landed : undefined;
  }
  connected = false;
  /** The retained result key of the channel's hosted subscription, once it was published. */
  key: string | undefined;
  private stop: (() => void) | undefined;
  private readonly answer: OnUpdateCallback = (value) =>
    this.answers.push(value as Row[] | undefined);
  private readonly running = new Set<string>();
  /** Watch runs started so far. */
  runs = 0;

  private open(): LocalRunner {
    const runner = new LocalRunner({ loading }, this.store, runtime, { remote: true });
    runner.trace.subscribe((span) => {
      if (span.name !== "watch.notify" && span.name !== "watch.rerun") return;
      if (span.end === undefined) {
        this.running.add(span.id);
        if (span.name === "watch.rerun") this.runs += 1;
      } else this.running.delete(span.id);
    });
    return runner;
  }

  /**
   * The app reloads over the same store: a new runner whose remote has not started, and whose
   * watch subscribes again over the rows and retained result the store kept. Drawn: whether the
   * device is connected first, and whether its remote starts while that first run is in flight.
   */
  async reload(online: boolean, starting: boolean): Promise<void> {
    const watching = this.watching;
    // A page that goes away drops none of its queries: their retained results stay in the store.
    this.stop = undefined;
    this.runner.close();
    this.store.attached = false;
    this.running.clear();
    this.runner = this.open();
    this.connected = false;
    if (online) await this.flip();
    if (!watching) return;
    if (!starting) {
      await this.subscribe();
      return;
    }
    await this.quiet(() => {
      this.stop = this.runner.watch("loading:all", { channel: "c" }, this.answer);
      this.store.attached = true;
      return this.runner.remote.scope.write();
    });
    await this.scoped();
  }

  /** Runs `act`, then waits until no watch run it started is still open. */
  private async quiet(act: () => unknown): Promise<void> {
    await act();
    await new Promise((resolve) => setTimeout(resolve, 0));
    await until(() => this.running.size === 0);
  }

  static local(rank: number): string {
    return localIdForKey("messages", `m${rank}`);
  }

  static hosted(rank: number): string {
    return hostedIdNamed(`h${rank}`);
  }

  get watching(): boolean {
    return this.stop !== undefined;
  }

  /** The ranks the store holds. */
  held(): number[] {
    return [...this.store.docs.values()]
      .map((doc) => Number(doc["rank"]))
      .sort((left, right) => left - right);
  }

  async subscribe(): Promise<void> {
    await this.quiet(() => {
      this.stop = this.runner.watch("loading:all", { channel: "c" }, this.answer);
    });
    if (this.store.attached) await this.scoped();
  }

  /** The device's remote starts: the scope is written and every watch asked its scope again. */
  async attach(): Promise<void> {
    this.store.attached = true;
    await this.quiet(() => this.runner.remote.scope.write());
    if (this.watching) await this.scoped();
  }

  private async scoped(): Promise<void> {
    await until(() => (this.store.scope?.subscriptions.length ?? 0) === 1);
    this.key = this.store.subscription.resultCacheKey;
  }

  /** The app drops the query: a hosted one's retained result leaves with it, its rows on release. */
  async unsubscribe(): Promise<void> {
    this.stop?.();
    this.stop = undefined;
    const { key } = this;
    if (this.store.attached && key !== undefined) await until(() => !this.store.results.has(key));
  }

  async flip(): Promise<void> {
    this.connected = !this.connected;
    await this.quiet(() => this.runner.remote.connected?.(this.connected));
  }

  /** The deployment's copy of the channel lands: every row of `truth` and the retained result. */
  async land(key: string, truth: readonly number[]): Promise<void> {
    for (const rank of truth) {
      const localId = Device.local(rank);
      const doc = { _id: localId, _creationTime: rank, channel: "c", rank };
      this.store.docs.set(localId, doc);
      this.store.bases.set(localId, { ...doc, _id: Device.hosted(rank) });
      this.store.ids.set(`messages\0${localId}`, {
        table: "messages",
        localId,
        mapping: "mapped",
        convexId: Device.hosted(rank),
        createdTime: 1,
        updatedTime: 1,
      });
    }
    await this.store.result.write(
      entry(
        key,
        "loading:all",
        truth.map((rank) => ({
          _id: Device.hosted(rank),
          _creationTime: rank,
          channel: "c",
          rank,
        })),
      ),
    );
    this.landed = [...truth];
    await this.tick([key]);
  }

  /** The device releases the query it dropped: its rows and retained result leave the store. */
  async release(key: string): Promise<void> {
    const held = [...this.store.docs.keys()];
    this.store.docs.clear();
    this.store.bases.clear();
    this.store.ids.clear();
    this.store.results.delete(key);
    await this.tick([], held);
  }

  /** A pull that changed `ids`, every row the store holds unless named. */
  private async tick(
    changedResults: string[],
    ids: string[] = [...this.store.docs.keys()],
  ): Promise<void> {
    await this.quiet(() =>
      consumeRemoteTick(
        {
          ...emptyRemoteTick(),
          changedResults,
          changedRows: ids.map((id) => ({ table: "messages", id, fields: [] })),
          pullAttempted: 1,
        },
        this.runner,
      ),
    );
  }
}

describe("a connected device shows the deployment's copy", () => {
  /**
   * Law: while the device is connected, a watch with a hosted subscription answers only once the
   * deployment's copy of what it reads has landed, and is loading (`undefined`) until then; while
   * it is offline, it answers from the store. Drawn subscribes, unsubscribes and resubscribes,
   * copies landing late, releases of a dropped query, connectivity flips and reloads whose remote
   * starts after the watch first answered: every defined answer equals the deployment's landed copy while
   * connected and the store while offline, a watch whose copy the store holds never stays loading,
   * and every row it shows is one a mutation made right after it reads from the store (AGENTS.md,
   * "Pages").
   */
  test("a defined answer is the deployment's copy online and the store offline, across drawn subscriptions, arrivals and flips", async () => {
    await hegel.testAsync(async (tc) => {
      const device = new Device();
      device.store.attached = tc.draw(gs.booleans());
      const truth = new Set<number>();
      try {
        await device.subscribe();
        const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 12 }));
        for (let step = 0; step < steps; step += 1) {
          const kind = tc.draw(
            gs.sampledFrom([
              "write",
              "land",
              "flip",
              "unsubscribe",
              "release",
              "subscribe",
              "attach",
              "reload",
            ] as const),
          );
          const from = device.answers.length;
          switch (kind) {
            case "write":
              truth.add(tc.draw(gs.integers({ minValue: 1, maxValue: 6 })));
              break;
            case "land":
              if (device.watching && device.key !== undefined)
                await device.land(
                  device.key,
                  [...truth].sort((left, right) => left - right),
                );
              break;
            case "flip":
              await device.flip();
              break;
            case "unsubscribe":
              await device.unsubscribe();
              break;
            case "release":
              if (!device.watching && device.key !== undefined) await device.release(device.key);
              break;
            case "subscribe":
              if (!device.watching) await device.subscribe();
              break;
            case "attach":
              if (!device.store.attached) await device.attach();
              break;
            case "reload":
              await device.reload(tc.draw(gs.booleans()), tc.draw(gs.booleans()));
              break;
          }
          for (const answer of device.answers.slice(from)) {
            if (answer === undefined) {
              expect(device.connected && device.store.attached, "only a hosted watch loads").toBe(
                true,
              );
              continue;
            }
            const shown = answer.map((row) => row.rank);
            const hosted = device.connected && device.store.attached;
            const expected = hosted ? device.copy : device.held();
            expect(shown, JSON.stringify({ kind, connected: device.connected })).toEqual(expected);
            for (const row of answer)
              expect(
                await device.store.doc.read("messages", row._id),
                "a shown row is held",
              ).toBeDefined();
          }
          // What a hosted watch shows stands on the deployment's copy: it answers the copy the
          // store holds, never stays loading once it holds one, and loads until then.
          if (device.watching && device.connected && device.store.attached)
            expect(
              device.answers.at(-1)?.map((row) => row.rank),
              JSON.stringify({ kind }),
            ).toEqual(device.copy);
        }
      } finally {
        await device.unsubscribe();
        device.runner.close();
      }
    }, settings(200));
  }, 300_000);
});

describe("a reloaded device answers the copy its store kept", () => {
  /**
   * Law: a reload over a store holding the deployment's copy of a watch answers that copy once the
   * device is connected and its remote has started, whether the remote starts before the watch's
   * first run, while it is in flight, or after it, and whatever the connectivity at reload: the
   * watch never stays loading over a copy it holds (AGENTS.md, "Pages").
   */
  test("a reloaded watch answers its kept copy whenever its remote starts", async () => {
    await hegel.testAsync(async (tc) => {
      const device = new Device();
      try {
        device.store.attached = true;
        await device.subscribe();
        const copy = [1, 2, 3, 4].filter(() => tc.draw(gs.booleans()));
        await device.land(device.key ?? "", copy);
        await device.reload(tc.draw(gs.booleans()), tc.draw(gs.booleans()));
        if (!device.store.attached) await device.attach();
        if (!device.connected) await device.flip();
        expect(device.answers.at(-1)?.map((row) => row.rank)).toEqual(copy);
        // A scope written again re-runs no watch it already scoped.
        const runs = device.runs;
        await device.attach();
        expect(device.runs).toBe(runs);
      } finally {
        await device.unsubscribe();
        device.runner.close();
      }
    }, settings(50));
  }, 300_000);
});
