import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test, vi } from "vitest";

import { internal } from "../../src/component/_generated/api";
import { Blobs } from "../../src/component/blob";
import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import type { AuthoredOperation } from "../../src/merge/operation";
import { unhex } from "../../src/merge/identity";
import { bytesHash } from "../../src/lib/hash";
import { Host, type Address, type Cost, type MergeEffect } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

const BUCKETS = 64;
const encoder = new TextEncoder();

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
}

/** One scheduled fold as `protocol.fold` runs it, each execution measured. */
async function fold(host: Host, at: Address): Promise<{ read: Cost; write: Cost } | null> {
  const fieldId = await host.fieldId(at);
  const read = await host.measure((ctx) =>
    ctx.runQuery(internal.protocol.foldRead, { fieldId, epoch: 0 }),
  );
  const folded = read.result;
  if (folded === null) return null;
  const appended = await Blobs.append(folded.base?.from ?? 0, folded.base?.state, folded.rest);
  const write = await host.measure((ctx) =>
    ctx.runMutation(internal.protocol.foldWrite, {
      fieldId,
      epoch: 0,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      from: folded.base?.from ?? 0,
      ...appended,
      clock: folded.clock,
      arena: folded.arena,
    }),
  );
  if ("finding" in folded.arena) throw new Error(folded.arena.finding);
  return { read: read.cost, write: write.cost };
}

const OPS = 250;

/**
 * A board holding `state` keys, folded, then a tail of `tail` drawn keys over `groups` groups,
 * folded: the seed fold's and the tail fold's executions, each measured.
 */
async function measure(tc: hegel.TestCase, state: number, tail: number, groups = 32) {
  const at: Address = { table: "projects", rowId: "projects:p1", field: "board" };
  const host = new Host({ databaseQueries: 1_000_000, documentsRead: 10_000_000 });
  const board = new Board(at);
  expect((await host.push([await board.open()])).result.outcome).toBe("applied");
  for (let start = 0; start < state; start += OPS) {
    const keys = Array.from({ length: Math.min(OPS, state - start) }, (_, i) => start + i);
    expect((await host.push([await board.assign(keys, "todo")])).result.outcome).toBe("applied");
  }
  const seeded = state === 0 ? null : await fold(host, at);
  const space = Math.max(state, tail);
  const stride = tc.draw(gs.integers({ minValue: 1, maxValue: space }));
  const offset = tc.draw(gs.integers({ minValue: 0, maxValue: space - 1 }));
  const value = tc.draw(gs.text({ minSize: 1, maxSize: 8 }));
  const per = Math.ceil(tail / groups);
  for (let start = 0; start < tail; start += per) {
    const keys = Array.from(
      { length: Math.min(per, tail - start) },
      (_, i) => (offset + (start + i) * stride) % space,
    );
    expect((await host.push([await board.assign(keys, value)])).result.outcome).toBe("applied");
  }
  return { seeded, folded: await fold(host, at) };
}

const curve = async (label: string, state: number, tail: number) => {
  const runs: Awaited<ReturnType<typeof measure>>[] = [];
  await hegel.testAsync(async (tc) => {
    runs.push(await measure(tc, state, tail));
  }, settings(2));
  for (const run of runs) {
    console.log(
      JSON.stringify({
        label,
        state,
        tail,
        seed: run.seeded,
        read: run.folded?.read,
        write: run.folded?.write,
      }),
    );
  }
};

// Twenty minutes in convex-test's in-memory store: a measurement run on demand, not a lane gate.
test.runIf(process.env.EMBEDDED_FOLD_CURVES === "1")(
  "fold work per execution against state and tail",
  async () => {
    vi.useFakeTimers();
    for (const state of [1_000, 4_000, 8_000, 16_000]) await curve("state", state, 320);
    for (const tail of [32, 320, 3_200]) await curve("tail", 4_000, tail);
    vi.useRealTimers();
  },
);
