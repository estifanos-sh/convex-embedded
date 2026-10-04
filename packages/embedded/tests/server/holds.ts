import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import type { Id } from "../../src/component/_generated/dataModel";
import { Blobs } from "../../src/component/blob";
import { bytesHash } from "../../src/lib/hash";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

// At the wire's 192 KiB a state image of this field never spans two chunks; at 2 KiB one spans
// several, so a read and a collection slice can stop between them.
vi.mock("../../src/contract/generated", async (actual) => ({
  ...(await actual<typeof import("../../src/contract/generated")>()),
  WIRE_BLOB_CHUNK_BYTES: 2_048,
}));

const views: Address = { table: "documents", rowId: "documents:retained", field: "views" };

type Reason = "export" | "read";

async function add(host: Host) {
  await host.edit(views, "count", (editor) => editor.add({ delta: 1n }));
}

async function hold(host: Host, reason: Reason, checkpointId?: Id<"checkpoints">, ttlMs = 60_000) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(internal.protocol.hold, {
    fieldId,
    reason,
    ...(checkpointId === undefined ? {} : { checkpointId }),
    ttlMs,
  });
}

async function collect(host: Host, limit = 1024) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(internal.protocol.collect, { fieldId, limit });
}

const LIMITS = [1, 2, 3, 5, 8, 64] as const;

type Snapshot = { effects: string[]; groups: string[]; checkpoints: string[] };

type Held = {
  id: Id<"holds">;
  checkpointId?: Id<"checkpoints">;
  live: boolean;
  kept: Snapshot;
};

/**
 * Drawn growth, folds, holds live and expired, releases, scheduled passes and collection slices of
 * drawn limits on one field, and every state image a checkpoint named read back by a device.
 */
class Retained {
  readonly host = new Host();
  adds = 0;
  readonly holds: Held[] = [];
  readonly checkpoints = new Set<Id<"checkpoints">>();
  readonly images = new Map<Id<"blobs">, { bytes: string[] }>();
  latest: Id<"checkpoints"> | undefined;

  constructor(readonly tc: hegel.TestCase) {}

  async snapshot(): Promise<Snapshot> {
    return await this.host.convex.run(async (ctx) => {
      const fieldId = await this.host.fieldIdIn(ctx, views);
      const ids = async (table: "effects" | "groups" | "checkpoints") =>
        (await ctx.db.query(table).collect())
          .filter((row) => row.fieldId === fieldId)
          .map((row) => String(row._id));
      return {
        effects: await ids("effects"),
        groups: await ids("groups"),
        checkpoints: await ids("checkpoints"),
      };
    });
  }

  async grow(fold = false, counts: readonly number[] = [1, 7, 32]) {
    const count = this.tc.draw(gs.sampledFrom(counts));
    for (let each = 0; each < count; each += 1) {
      await add(this.host);
    }
    this.adds += count;
    await this.host.folds();
    // A fold is due only every few groups; one run off that cadence folds whatever tail is left.
    if (fold || this.tc.draw(gs.booleans())) await this.host.fold(views);
    const known = await this.host.convex.run(async (ctx) => {
      const fieldId = await this.host.fieldIdIn(ctx, views);
      const rows = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
        .collect();
      return await Promise.all(
        rows.map(async (row) => ({
          id: row._id,
          image: row.imageBlobId,
          bytes:
            row.imageBlobId === undefined
              ? []
              : await Promise.all(
                  (
                    (await new Blobs(ctx).chunks(row.imageBlobId, Number.MAX_SAFE_INTEGER)) ?? []
                  ).map(async (chunk) => await bytesHash(chunk.bytes)),
                ),
        })),
      );
    });
    for (const { id, image, bytes } of known) {
      this.checkpoints.add(id);
      if (image !== undefined && !this.images.has(image)) this.images.set(image, { bytes });
    }
    this.latest = known.at(-1)?.id ?? this.latest;
  }

  async hold(reader = false) {
    if (this.adds === 0) return;
    const named = [...this.checkpoints];
    const kept = await this.snapshot();
    const checkpointId =
      !reader && named.length > 0 && this.tc.draw(gs.booleans())
        ? this.tc.draw(gs.sampledFrom(named))
        : undefined;
    if (checkpointId !== undefined && !kept.checkpoints.includes(checkpointId)) return;
    const live = reader || this.tc.draw(gs.booleans());
    const reason = this.tc.draw(gs.sampledFrom(["export", "read"] as const));
    const id = await hold(this.host, reason, checkpointId, live ? 3_600_000 : -1);
    this.holds.push({
      id,
      ...(checkpointId === undefined ? {} : { checkpointId }),
      live,
      kept,
    });
  }

  /**
   * A reader holds the field while folds run under it, so each superseded checkpoint and its image
   * stay; once released, collection takes them, in slices.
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
    await this.host.convex.mutation(internal.protocol.release, { holdId: held.id });
    held.live = false;
  }

  async collect() {
    if (this.adds === 0) return;
    const limit = this.tc.draw(gs.sampledFrom(LIMITS));
    const collected = await collect(this.host, limit);
    expect(collected.deleted).toBeLessThanOrEqual(limit);
  }

  /** Every state image a checkpoint ever named reads as stale or as exactly the chunks written. */
  async reads() {
    for (const [id, known] of this.images) {
      const read = await this.host.convex.query(api.protocol.checkpointRead, {
        ...views,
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
    if (this.adds === 0) return;
    const now = await this.snapshot();
    // The log below an image's cut goes; every group's facts stay.
    expect(now.effects.length).toBeLessThanOrEqual(this.adds);
    expect(now.groups).toHaveLength(this.adds);
    if (this.latest !== undefined) expect(now.checkpoints).toContain(this.latest);
    for (const held of this.holds.filter((each) => each.live)) {
      if (held.checkpointId !== undefined) {
        expect(now.checkpoints).toContain(held.checkpointId);
        continue;
      }
      expect(now.checkpoints).toEqual(expect.arrayContaining(held.kept.checkpoints));
    }
    await this.reads();
  }

  /** Once every hold is released and collection runs to its end, only the log and newest checkpoint are left. */
  async drain() {
    if (this.adds === 0) return;
    for (const held of this.holds) {
      if (!held.live) continue;
      await this.host.convex.mutation(internal.protocol.release, { holdId: held.id });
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
    // With one checkpoint left, the log keeps exactly the effects past its image's cut.
    const past = await this.host.convex.run(async (ctx) => {
      const fieldId = await this.host.fieldIdIn(ctx, views);
      const [checkpoint] = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
        .collect();
      const floor = checkpoint?.image?.through;
      const kept = await ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_appendcursor", (q) =>
          floor === undefined
            ? q.eq("fieldId", fieldId)
            : q.eq("fieldId", fieldId).gt("appendCursor", floor),
        )
        .collect();
      return kept.length;
    });
    expect(now.effects).toHaveLength(past);
    expect(now.groups).toHaveLength(this.adds);
    expect(now.checkpoints).toEqual(this.latest === undefined ? [] : [this.latest]);
    await this.reads();
  }
}

describe("history retention under holds", () => {
  test("under drawn growth, folds, holds, folds under a reader, releases, passes and collection slices, nothing an unexpired hold names and nothing but superseded checkpoints is collected, every checkpoint reads whole or stale, and slices of any limit reach one end state", async () => {
    await hegel.testAsync(async (tc) => {
      const run = new Retained(tc);
      await run.grow();
      const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 10 }));
      for (let step = 0; step < steps; step += 1) {
        switch (
          tc.draw(gs.sampledFrom(["grow", "hold", "read", "release", "pass", "collect"] as const))
        ) {
          case "grow":
            await run.grow();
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
