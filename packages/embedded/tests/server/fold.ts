import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { Arena, RANGES } from "../../src/component/merge/arena";
import { FOLD_OPERATIONS } from "../../src/component/merge/field";
import { Clock } from "../../src/merge/clock";
import { Frame, Update } from "../../src/merge/frame";
import type { AuthoredOperation } from "../../src/merge/operation";
import { unhex } from "../../src/merge/identity";
import { bytesHash } from "../../src/lib/hash";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { hostedOf } from "../testkit/merge/lineage";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const BUCKETS = 64;
const OPS = 250;
const encoder = new TextEncoder();
/**
 * The index ranges any one fold or rebuild execution may read, whatever the field holds: the
 * field, checkpoint, tail and blob reads, and each tree's leaves in at most `RANGES` a round (a
 * second round only to merge leaves a retraction emptied).
 */
const FLAT_RANGES = 4 * RANGES + 32;
/** Bytes one execution may read: its tail, a blob chunk, the directories and the touched leaves. */
const FLAT_BYTES = 8 * 1024 * 1024;

/** One device writing a workflow board: bucket maps under the root, then keys assigned in them. */
class Board {
  readonly #actor: Uint8Array;
  readonly #clock = new Clock(0n);
  #counter = 0n;
  readonly buckets: Uint8Array[] = [];

  constructor(
    readonly at: Address,
    readonly actorId = "07070707070707070707070707070707",
  ) {
    this.#actor = unhex(actorId);
  }

  #group(): Uint8Array {
    const id = new Uint8Array(24);
    id.set(this.#actor);
    new DataView(id.buffer).setBigUint64(16, this.#counter, false);
    return id;
  }

  async #effect(operations: AuthoredOperation[]): Promise<MergeEffect> {
    const frame = new Frame(
      {
        groupId: this.#group(),
        epoch: 0n,
        authorContextRoot: unhex(this.#clock.root),
        authorContext: this.#clock.context.leaves,
      },
      operations,
    );
    this.#clock.advance(frame.group, frame.root, frame.context);
    this.#counter += 1n;
    const payload = frame.bytes.slice().buffer;
    const hash = await bytesHash(payload);
    return {
      effectId: `${this.at.rowId}/${this.at.field}:${this.actorId}:${this.#counter}`,
      actorId: this.actorId,
      ...this.at,
      kind: "doc",
      paged: false,
      payload,
      hash,
      intent: { op: "merge", updateHash: hash },
    };
  }

  /** The group publishing every bucket map under the root. */
  open(): Promise<MergeEffect> {
    const group = this.#group();
    const operations: AuthoredOperation[] = [];
    for (let index = 0; index < BUCKETS; index += 1) {
      const created = new Uint8Array(25);
      created.set(group);
      created[24] = operations.length;
      this.buckets.push(created);
      operations.push({ type: "containerCreate", kind: 3 });
      operations.push({
        type: "mapAssign",
        address: null,
        key: encoder.encode(`b${index}`),
        value: { kind: "container", operationId: created },
      });
    }
    return this.#effect(operations);
  }

  /** One group assigning each key its value, in the bucket the key names. */
  assign(keys: readonly number[], value: string): Promise<MergeEffect> {
    return this.#effect(
      keys.map((key) => ({
        type: "mapAssign",
        address: this.buckets[key % BUCKETS] ?? null,
        key: encoder.encode(`t${key}`),
        value: { kind: "string", value },
      })),
    );
  }

  async push(host: Host, effect: Promise<MergeEffect>): Promise<void> {
    expect((await host.push([await effect])).result.outcome).toBe("applied");
  }

  /** A board of `state` keys, pushed `OPS` keys a group. */
  async seed(host: Host, state: number): Promise<void> {
    await this.push(host, this.open());
    for (let start = 0; start < state; start += OPS) {
      const keys = Array.from({ length: Math.min(OPS, state - start) }, (_, i) => start + i);
      await this.push(host, this.assign(keys, "todo"));
    }
  }

  /** A drawn tail of `tail` keys over `groups` groups, strided through the board's key space. */
  async tail(host: Host, tc: hegel.TestCase, space: number, tail: number, groups: number) {
    const stride = tc.draw(gs.integers({ minValue: 1, maxValue: space }));
    const offset = tc.draw(gs.integers({ minValue: 0, maxValue: space - 1 }));
    const value = tc.draw(gs.text({ minSize: 1, maxSize: 8 }));
    const per = Math.ceil(tail / groups);
    for (let start = 0; start < tail; start += per) {
      const keys = Array.from(
        { length: Math.min(per, tail - start) },
        (_, i) => (offset + (start + i) * stride) % space,
      );
      await this.push(host, this.assign([...new Set(keys)], value));
    }
  }
}

/** What the field's unfolded tail would spend of a fold's budget. */
async function unfolded(host: Host, at: Address): Promise<number> {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    const tail = await ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const range = q.eq("fieldId", fieldId).eq("epoch", 0);
        const after = checkpoint?.throughCursor;
        return after === undefined ? range : range.gt("appendCursor", after);
      })
      .collect();
    return tail
      .flatMap((effect) => Update.decode(new Uint8Array(effect.bytes)).frames)
      .reduce((total, frame) => total + Arena.weight(frame), 0);
  });
}

/** Every execution stays flat in index ranges; the host refuses any past Convex's other limits. */
function flat(executions: readonly Cost[]): void {
  for (const cost of executions) {
    expect(cost.queries).toBeLessThanOrEqual(FLAT_RANGES);
    expect(cost.bytesRead).toBeLessThanOrEqual(FLAT_BYTES);
    expect(cost.bytesWritten).toBeLessThanOrEqual(FLAT_BYTES);
  }
}

/** The arena the field's checkpoint names reads as the engine materializes the log it folded. */
async function equivalent(host: Host, at: Address): Promise<void> {
  const arena = await host.arena(at);
  const fieldId = await host.fieldId(at);
  const effects = await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", 0),
      )
      .order("desc")
      .take(1);
    const through = checkpoint?.throughCursor;
    if (through === undefined) return [];
    return (
      await ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", 0).lte("appendCursor", through),
        )
        .collect()
    ).map((effect) => effect.bytes);
  });
  if (effects.length === 0) return expect(arena.root).toBeUndefined();
  const engine = hostedOf(effects);
  for (const effect of effects) engine.replay(effect);
  expect(arena.values).toEqual(engine.materialized("doc").table);
  expect(arena.pages).toBe(arena.live);
}

/** The widest of `executions` in each counted dimension. */
const widest = (executions: readonly Cost[]) =>
  executions.reduce<Partial<Cost>>(
    (top, cost) => ({
      queries: Math.max(top.queries ?? 0, cost.queries),
      documentsRead: Math.max(top.documentsRead ?? 0, cost.documentsRead),
      bytesRead: Math.max(top.bytesRead ?? 0, cost.bytesRead),
      documentsWritten: Math.max(top.documentsWritten ?? 0, cost.documentsWritten),
      bytesWritten: Math.max(top.bytesWritten ?? 0, cost.bytesWritten),
    }),
    {},
  );

test("a push schedules a fold before one writer's tail reaches the fold budget", async () => {
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:trigger", field: "board" };
    const host = new Host();
    const board = new Board(at);
    await board.push(host, board.open());
    const groups = tc.draw(gs.integers({ minValue: 1, maxValue: 96 }));
    for (let group = 0; group < groups; group += 1) {
      const size = tc.draw(gs.integers({ minValue: 1, maxValue: 160 }));
      const offset = tc.draw(gs.integers({ minValue: 0, maxValue: 4_000 }));
      const keys = Array.from({ length: size }, (_, i) => offset + i);
      await board.push(host, board.assign(keys, `v${group}`));
    }
    await host.folds();
    expect(await host.failed()).toEqual([]);
    expect(await unfolded(host, at)).toBeLessThan(FOLD_OPERATIONS);
    await equivalent(host, at);
  }, settings(6));
});

test("every fold execution stays under Convex's limits and flat at 16k keys of state and at the tail cap", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:p1", field: "board" };
    const host = new Host();
    const board = new Board(at);
    await board.seed(host, 16_000);
    const seeded = await host.fold(at);
    const tail = tc.draw(
      gs.integers({ minValue: 2 * FOLD_OPERATIONS, maxValue: 8 * FOLD_OPERATIONS }),
    );
    // A group carries at most 256 operations.
    const groups = tc.draw(gs.integers({ minValue: Math.ceil(tail / 256), maxValue: 64 }));
    await board.tail(host, tc, 16_000, tail, groups);
    const folded = await host.fold(at);
    for (const execution of [...seeded, ...folded]) flat([execution.read, execution.write]);
    console.log(
      JSON.stringify({
        tail,
        groups,
        read: widest([...seeded, ...folded].map((each) => each.read)),
        write: widest([...seeded, ...folded].map((each) => each.write)),
      }),
    );
    await equivalent(host, at);
  }, settings(2));
  vi.useRealTimers();
});

test("a rebuild at 16k keys of state runs in bounded steps and publishes the root the folds built", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "projects", rowId: "projects:p2", field: "board" };
    const host = new Host();
    const board = new Board(at);
    await board.seed(host, 16_000);
    await board.tail(host, tc, 16_000, 400, 4);
    await host.fold(at);
    const built = await host.arena(at);
    const fieldId = await host.fieldId(at);
    await host.convex.run(async (ctx) => {
      const [checkpoint] = await ctx.db
        .query("checkpoints")
        .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
          q.eq("fieldId", fieldId).eq("epoch", 0),
        )
        .order("desc")
        .take(1);
      const field = await ctx.db.get("fields", fieldId);
      if (checkpoint === undefined || field === null) throw new Error("checkpoint missing");
      await ctx.db.patch("checkpoints", checkpoint._id, { arena: undefined });
      await new Arena(ctx).schedule(field);
    });
    const steps = await host.rebuild(at);
    flat(steps);
    console.log(JSON.stringify({ steps: steps.length, step: widest(steps) }));
    expect(steps.length).toBeGreaterThan(1);
    const rebuilt = await host.arena(at);
    if (built.root === undefined || !("build" in built.root)) throw new Error("arena missing");
    const { groups, values, causal, count } = built.root;
    expect(rebuilt.root).toMatchObject({ groups, values, causal, count });
    expect(rebuilt.values).toEqual(built.values);
  }, settings(2));
  vi.useRealTimers();
});
