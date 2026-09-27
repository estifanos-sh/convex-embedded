import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import type { Id } from "../../src/component/_generated/dataModel";
import { Blobs } from "../../src/component/blob";
import { Retention } from "../../src/component/retention";
import { bytesHash } from "../../src/lib/hash";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

// At the wire's 192 KiB a checkpoint of this field never spans two chunks, so no fold would ever
// stand a blob on a base; at 2 KiB a few dozen groups span several.
vi.mock("../../src/contract/generated", async (actual) => ({
  ...(await actual<typeof import("../../src/contract/generated")>()),
  WIRE_BLOB_CHUNK_BYTES: 2_048,
}));

const views: Address = { table: "documents", rowId: "documents:retained", field: "views" };

type Reason = "restore" | "export" | "read";

async function add(host: Host, run: number) {
  await host.convex.mutation(api.protocol.author, {
    ...views,
    kind: "count",
    action: `run:${run}`,
    intent: { op: "add", delta: 1 },
  });
}

/** Bump the field to a new epoch as a restore does, leaving the epoch's history behind it. */
async function rotate(host: Host) {
  await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const field = await ctx.db.get(fieldId);
    if (field === null) throw new Error("field missing");
    await ctx.db.patch(fieldId, { epoch: field.epoch + 1 });
    await new Retention(ctx).retire(fieldId, field.epoch);
  });
}

async function hold(
  host: Host,
  reason: Reason,
  epoch: number,
  checkpointId?: Id<"checkpoints">,
  ttlMs = 60_000,
) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(api.protocol.hold, {
    fieldId,
    epoch,
    reason,
    ...(checkpointId === undefined ? {} : { checkpointId }),
    ttlMs,
  });
}

async function collect(host: Host, limit = 1024) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(api.protocol.collect, { fieldId, limit });
}

const LIMITS = [1, 2, 3, 5, 8, 64] as const;

type Snapshot = Map<number, { effects: string[]; groups: string[]; checkpoints: string[] }>;

type Held = {
  id: Id<"holds">;
  epoch: number;
  checkpointId?: Id<"checkpoints">;
  live: boolean;
  kept: Snapshot;
};

/**
 * Drawn growth, folds, epoch rotations, holds live and expired, releases, scheduled passes and
 * collection slices of drawn limits on one field; a fold over a held checkpoint spanning several
 * chunks stands its blob on the held one as a base.
 */
class Retained {
  readonly host = new Host();
  epoch = 0;
  runs = 0;
  readonly adds = new Map<number, number>();
  readonly holds: Held[] = [];
  readonly chunks = new Map<Id<"checkpoints">, { epoch: number; bytes: string[] }>();
  latest: Id<"checkpoints"> | undefined;

  constructor(readonly tc: hegel.TestCase) {}

  async snapshot(): Promise<Snapshot> {
    const entries = await this.host.convex.run(async (ctx) => {
      const fieldId = await this.host.fieldIdIn(ctx, views);
      const out: [number, { effects: string[]; groups: string[]; checkpoints: string[] }][] = [];
      for (let epoch = 0; epoch <= this.epoch; epoch += 1) {
        const ids = async (table: "effects" | "groups" | "checkpoints") =>
          (await ctx.db.query(table).collect())
            .filter((row) => row.fieldId === fieldId && row.epoch === epoch)
            .map((row) => String(row._id));
        out.push([
          epoch,
          {
            effects: await ids("effects"),
            groups: await ids("groups"),
            checkpoints: await ids("checkpoints"),
          },
        ]);
      }
      return out;
    });
    return new Map(entries);
  }

  async grow(fold = false, counts: readonly number[] = [1, 7, 32]) {
    const count = this.tc.draw(gs.sampledFrom(counts));
    for (let each = 0; each < count; each += 1) {
      await add(this.host, this.runs);
      this.runs += 1;
    }
    this.adds.set(this.epoch, (this.adds.get(this.epoch) ?? 0) + count);
    await this.host.folds();
    // A fold is due only every few groups; one run off that cadence folds whatever tail is left.
    if (fold || this.tc.draw(gs.booleans())) await this.host.fold(views, this.epoch);
    const known = await this.host.convex.run(async (ctx) => {
      const fieldId = await this.host.fieldIdIn(ctx, views);
      const rows = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", this.epoch),
        )
        .collect();
      return await Promise.all(
        rows.map(async (row) => ({
          id: row._id,
          bytes: await Promise.all(
            ((await new Blobs(ctx).chunks(row.blobId, Number.MAX_SAFE_INTEGER)) ?? []).map(
              async (chunk) => await bytesHash(chunk.bytes),
            ),
          ),
        })),
      );
    });
    for (const { id, bytes } of known) {
      if (!this.chunks.has(id)) this.chunks.set(id, { epoch: this.epoch, bytes });
    }
    this.latest = known.at(-1)?.id ?? this.latest;
  }

  async rotate() {
    if (!this.adds.has(this.epoch)) return;
    await rotate(this.host);
    this.epoch += 1;
    this.latest = undefined;
  }

  async hold(reader = false) {
    if (this.adds.size === 0) return;
    const epoch = reader
      ? this.epoch
      : this.tc.draw(gs.integers({ minValue: 0, maxValue: this.epoch }));
    const named = [...this.chunks].filter(([, known]) => known.epoch === epoch).map(([id]) => id);
    const kept = await this.snapshot();
    const checkpointId =
      !reader && named.length > 0 && this.tc.draw(gs.booleans())
        ? this.tc.draw(gs.sampledFrom(named))
        : undefined;
    if (checkpointId !== undefined && !kept.get(epoch)?.checkpoints.includes(checkpointId)) return;
    const live = reader || this.tc.draw(gs.booleans());
    const reason = this.tc.draw(gs.sampledFrom(["restore", "export", "read"] as const));
    const id = await hold(this.host, reason, epoch, checkpointId, live ? 3_600_000 : -1);
    this.holds.push({
      id,
      epoch,
      ...(checkpointId === undefined ? {} : { checkpointId }),
      live,
      kept,
    });
  }

  /**
   * A reader holds the current epoch while folds run under it, so each fold stands its blob on the
   * held one; once released, collection takes a superseded blob another fold stepped past, in slices.
   */
  async read() {
    await this.hold(true);
    const folds = this.tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
    // Each growth is enough for a fold and small enough to often stay within the last chunk.
    for (let fold = 0; fold < folds; fold += 1) await this.grow(true, [4, 7]);
  }

  async release() {
    const live = this.holds.filter((held) => held.live);
    if (live.length === 0) return;
    const held = this.tc.draw(gs.sampledFrom(live));
    await this.host.convex.mutation(api.protocol.release, { holdId: held.id });
    held.live = false;
  }

  async collect() {
    if (this.adds.size === 0) return;
    const limit = this.tc.draw(gs.sampledFrom(LIMITS));
    const collected = await collect(this.host, limit);
    expect(collected.deleted).toBeLessThanOrEqual(limit);
  }

  /** Every checkpoint ever folded reads as stale or as exactly the chunks it was folded with. */
  async reads() {
    for (const [id, known] of this.chunks) {
      const read = await this.host.convex.query(api.protocol.checkpointRead, {
        ...views,
        epoch: known.epoch,
        checkpointId: id,
        cursor: null,
      });
      if ("kind" in read) continue;
      expect(
        await Promise.all(read.chunks.map(async (chunk) => await bytesHash(chunk.bytes))),
      ).toEqual(known.bytes.slice(0, 16));
    }
  }

  async check() {
    if (this.adds.size === 0) return;
    const now = await this.snapshot();
    const current = now.get(this.epoch);
    expect(current?.effects).toHaveLength(this.adds.get(this.epoch) ?? 0);
    expect(current?.groups).toHaveLength(this.adds.get(this.epoch) ?? 0);
    if (this.latest !== undefined) expect(current?.checkpoints).toContain(this.latest);
    for (const held of this.holds.filter((each) => each.live)) {
      const at = now.get(held.epoch);
      const then = held.kept.get(held.epoch);
      if (held.checkpointId !== undefined) {
        expect(at?.checkpoints).toContain(held.checkpointId);
        continue;
      }
      for (const table of ["effects", "groups", "checkpoints"] as const) {
        expect(at?.[table]).toEqual(expect.arrayContaining(then?.[table] ?? []));
      }
    }
    await this.reads();
  }

  /** Once every hold is released and collection runs to its end, only the current epoch's log and newest checkpoint are left. */
  async drain() {
    if (this.adds.size === 0) return;
    for (const held of this.holds) {
      if (!held.live) continue;
      await this.host.convex.mutation(api.protocol.release, { holdId: held.id });
      held.live = false;
    }
    const limit = this.tc.draw(gs.sampledFrom(LIMITS));
    let collected = await collect(this.host, limit);
    for (let slice = 0; !collected.isDone; slice += 1) {
      expect(slice).toBeLessThan(10_000);
      expect(collected.deleted).toBeGreaterThan(0);
      await this.reads();
      collected = await collect(this.host, limit);
    }
    expect(await collect(this.host, limit)).toEqual({
      deleted: 0,
      isDone: true,
      held: [],
      invalidated: [],
    });
    const now = await this.snapshot();
    for (const [epoch, held] of now) {
      if (epoch === this.epoch) {
        expect(held.effects).toHaveLength(this.adds.get(epoch) ?? 0);
        expect(held.groups).toHaveLength(this.adds.get(epoch) ?? 0);
        expect(held.checkpoints).toEqual(this.latest === undefined ? [] : [this.latest]);
      } else {
        expect(held).toEqual({ effects: [], groups: [], checkpoints: [] });
      }
    }
    await this.reads();
  }
}

describe("history retention under holds", () => {
  test("under drawn growth, folds, rotations, holds, folds under a reader, releases, passes and collection slices, nothing an unexpired hold names and nothing of the current epoch but superseded checkpoints is collected, every checkpoint reads whole or stale, and slices of any limit reach one end state", async () => {
    await hegel.testAsync(async (tc) => {
      const run = new Retained(tc);
      await run.grow();
      const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 10 }));
      for (let step = 0; step < steps; step += 1) {
        switch (
          tc.draw(
            gs.sampledFrom([
              "grow",
              "rotate",
              "hold",
              "read",
              "release",
              "pass",
              "collect",
            ] as const),
          )
        ) {
          case "grow":
            await run.grow();
            break;
          case "rotate":
            await run.rotate();
            break;
          case "hold":
            await run.hold();
            break;
          case "read":
            await run.read();
            break;
          case "release":
            await run.release();
            break;
          case "pass":
            await run.host.folds();
            break;
          case "collect":
            await run.collect();
            break;
        }
        await run.check();
      }
      await run.drain();
    }, settings(200));
  }, 600_000);
});
