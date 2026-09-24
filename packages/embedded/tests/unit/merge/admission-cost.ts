import { writeFileSync } from "node:fs";
import { performance } from "node:perf_hooks";

import { describe, expect, test } from "vitest";

import { Blobs } from "../../../src/component/blob";
import { commit } from "../../../src/component/protocol";
import { Admission } from "../../../src/component/merge/admission";
import { FieldEngine, rootKind, type MergeKind } from "../../../src/component/merge/engine";
import { Effects } from "../../../src/component/merge/effect";
import { Fields } from "../../../src/component/merge/field";
import { Known, type History } from "../../../src/component/merge/history";
import type { MutationCtx } from "../../../src/component/server";
import { bytesHash } from "../../../src/lib/hash";
import type { ContextLeaf } from "../../../src/merge/clock";
import type { Frame } from "../../../src/merge/frame";
import { concat, hex, unhex } from "../../../src/merge/identity";
import type { AuthoredOperation } from "../../../src/merge/operation";
import { commitContext, commitRequest, type CommitEffect } from "../../testkit/commit";
import { database } from "../../testkit/database";
import { frame, operationId } from "../../testkit/merge/requirement";
import * as fn from "../../testkit/registered";
import { forged } from "../../testkit/value";

/**
 * What admitting one small structural group costs as the field's history grows.
 *
 * Every case pushes one group standing on the whole history onto a field seeded the way the
 * component holds one after a fold: a checkpoint with its clock, and the effect and group rows of
 * every group it folds. `EMBEDDED_ADMISSION_COST=<file>` writes the full table there; the lane
 * asserts the bound alone.
 *
 * Every push here states no requirement. A push that does is judged on the folded field — its
 * checkpoint and tail — so its cost follows the field's size; that is the price of a requirement,
 * paid only by the updates that state one, and it is not bounded here.
 */

const AUTHOR = unhex("0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a");
const encoder = new TextEncoder();
/** Where `EMBEDDED_ADMISSION_COST` names a file, the full table is written there as JSON. */
const report = process.env.EMBEDDED_ADMISSION_COST;

type Shape = "plain" | "nested" | "page" | "text";
type Case = { readonly kind: MergeKind; readonly history: Frame[]; readonly push: Frame };

const leaf = (counter: number): ContextLeaf[] =>
  counter < 0 ? [] : [{ actor: AUTHOR, counter: BigInt(counter), height: BigInt(counter + 1) }];

const scalar = (operation: Uint8Array, offset: number): Uint8Array =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 255));

const pusher = (index: number): Uint8Array => {
  const actor = new Uint8Array(16).fill(0xb0);
  actor[15] = index + 1;
  return actor;
};

/** The text each group of a text-shaped history writes: 1 KiB, so 1k groups hold about 1 MiB. */
const written = "a".repeat(1_024);

/** A history of `groups` groups from one author, and a push from another standing on all of it. */
function shaped(shape: Shape, groups: number, pushIndex = 0): Case {
  const history: Frame[] = [];
  const last = groups - 1;
  const push = (operation: AuthoredOperation): Frame =>
    frame(pusher(pushIndex), 0n, leaf(last), [operation]);
  if (shape === "plain") {
    for (let counter = 0; counter < groups; counter += 1) {
      history.push(
        frame(AUTHOR, BigInt(counter), leaf(counter - 1), [
          {
            type: "mapAssign",
            address: null,
            key: encoder.encode(`k${counter}`),
            value: { kind: "string", value: "v" },
          },
        ]),
      );
    }
    return {
      kind: "doc",
      history,
      push: push({
        type: "mapAssign",
        address: null,
        key: encoder.encode("x"),
        value: { kind: "string", value: "y" },
      }),
    };
  }
  if (shape === "nested" || shape === "page") {
    const chunk = shape === "page" ? written : "ab";
    const end = Array.from(chunk).length - 1;
    const body = operationId(AUTHOR, 0n, 0);
    history.push(
      frame(
        AUTHOR,
        0n,
        [],
        [
          { type: "containerCreate", kind: 5 },
          {
            type: "mapAssign",
            address: null,
            key: encoder.encode("body"),
            value: { kind: "container", operationId: body },
          },
        ],
      ),
    );
    for (let counter = 1; counter < groups; counter += 1) {
      const after = counter === 1 ? null : scalar(operationId(AUTHOR, BigInt(counter - 1), 0), end);
      history.push(
        frame(AUTHOR, BigInt(counter), leaf(counter - 1), [
          { type: "textInsert", address: body, after, text: encoder.encode(chunk) },
        ]),
      );
    }
    return {
      kind: "doc",
      history,
      push: push({
        type: "textInsert",
        address: body,
        after: scalar(operationId(AUTHOR, BigInt(last), 0), end),
        text: encoder.encode("x"),
      }),
    };
  }
  const chunk = written;
  const end = chunk.length - 1;
  for (let counter = 0; counter < groups; counter += 1) {
    const after = counter === 0 ? null : scalar(operationId(AUTHOR, BigInt(counter - 1), 0), end);
    history.push(
      frame(AUTHOR, BigInt(counter), leaf(counter - 1), [
        { type: "textInsert", address: null, after, text: encoder.encode(chunk) },
      ]),
    );
  }
  return {
    kind: "text",
    history,
    push: push({
      type: "textInsert",
      address: null,
      after: scalar(operationId(AUTHOR, BigInt(last), 0), end),
      text: encoder.encode("x"),
    }),
  };
}

async function effect(bytes: Uint8Array, kind: MergeKind, effectId: string): Promise<CommitEffect> {
  const payload = bytes.slice().buffer;
  const hash = await bytesHash(payload);
  return {
    effectId,
    actorId: hex(bytes.subarray(4, 20)),
    table: "documents",
    rowId: "documents:1",
    field: "body",
    kind,
    payload,
    hash,
    intent: { op: "merge", updateHash: hash },
  };
}

/** A component store holding `history` folded: its checkpoint and clock, and every row it wrote. */
async function seeded({ kind, history }: Case) {
  const store = database({});
  const ctx = commitContext(store);
  const mutation = forged<MutationCtx>(ctx);
  const fields = new Fields<MutationCtx>(mutation);
  const effects = new Effects<MutationCtx>(mutation);
  const field = await fields.create(
    { table: "documents", rowId: "documents:1", field: "body" },
    kind,
    0,
  );
  const engine = new FieldEngine();
  for (const [index, group] of history.entries()) {
    engine.replay(group.bytes.slice().buffer);
    await effects.write(field, forged(await effect(group.bytes, kind, `seed:${index}`)), 0, [
      {
        groupId: group.group.id,
        height: BigInt(index + 1),
        known: Known.of(group),
        root: group.root,
        context: group.context,
      },
    ]);
  }
  const snapshot = engine.snapshot();
  if (snapshot === null) throw new Error("the history fits one checkpoint");
  const hash = await bytesHash(snapshot);
  const blobId = await new Blobs<MutationCtx>(mutation).write(
    await Blobs.split(snapshot.buffer),
    hash,
  );
  if (blobId === null) throw new Error("the checkpoint blob was written");
  await fields.checkpointWrite(field, {
    throughCursor: store.commitTs(),
    blobId,
    bytes: snapshot.byteLength,
    hash,
    clock: engine.exportClock(),
  });
  store.beginCommit();
  return { store, ctx, engine };
}

/** The tables a push reads the field's history from; a query on one is one indexed read. */
const HISTORY = ["groups", "effects", "checkpoints", "chunks"] as const;

const median = (values: readonly number[]): number => {
  const sorted = values.toSorted((left, right) => left - right);
  return sorted[Math.floor(sorted.length / 2)] ?? 0;
};

/**
 * One push through the component commit: its time, whether it read the field's checkpoint, and
 * how many indexed history reads it made. The in-memory database scans a table per query, so the
 * read count, not the time, is what stays flat as history grows.
 */
async function pushed(shape: Shape, groups: number, runs: number) {
  const base = shaped(shape, groups);
  const { store, ctx } = await seeded(base);
  const times: number[] = [];
  const heap: number[] = [];
  const reads: number[] = [];
  let folds = 0;
  for (let run = 0; run < runs; run += 1) {
    const { push } = shaped(shape, groups, run);
    const request = {
      ...commitRequest([await effect(push.bytes, base.kind, `push:${run}`)], [], run + 1),
    };
    const chunks = store.queries("chunks");
    const queried = HISTORY.reduce((total, table) => total + store.queries(table), 0);
    const before = process.memoryUsage().heapUsed;
    const started = performance.now();
    await fn.invoke(commit, ctx, { request });
    times.push(performance.now() - started);
    heap.push(process.memoryUsage().heapUsed - before);
    if (store.queries("chunks") > chunks) folds += 1;
    reads.push(HISTORY.reduce((total, table) => total + store.queries(table), 0) - queried);
    store.beginCommit();
  }
  return {
    ms: median(times),
    heapKiB: Math.round(median(heap) / 1024),
    folds,
    historyQueries: median(reads),
  };
}

/**
 * The history reads admission makes judging a push against an engine already holding `groups`:
 * the same judgement `FieldEngine.admit` makes for a push without requirements, read through a
 * history that counts what it is asked.
 */
function examined(shape: Shape, groups: number): number {
  const { kind, history, push } = shaped(shape, groups);
  const engine = new FieldEngine();
  for (const group of history) engine.replay(group.bytes.slice().buffer);
  let reads = 0;
  const counting: History = {
    get epoch() {
      reads += 1;
      return engine.epoch;
    },
    held: (groupId) => {
      reads += 1;
      return engine.held(groupId);
    },
    height: (groupId) => {
      reads += 1;
      return engine.height(groupId);
    },
    cut: (groupId) => {
      reads += 1;
      return engine.cut(groupId);
    },
  };
  const judged = new Admission(counting, rootKind(kind)).judge([push], new Set());
  if (!("placed" in judged))
    throw new Error(`the push was not admitted: ${JSON.stringify(judged)}`);
  return reads;
}

/** Admission alone, against an engine already holding the history: the judgement a fold feeds. */
function judged(shape: Shape, groups: number, runs: number) {
  const { kind, history, push } = shaped(shape, groups);
  const engine = new FieldEngine();
  for (const group of history) engine.replay(group.bytes.slice().buffer);
  const times: number[] = [];
  for (let run = 0; run < runs; run += 1) {
    const started = performance.now();
    const admitted = engine.admit(kind, [push]);
    times.push(performance.now() - started);
    if (!("placed" in admitted))
      throw new Error(`the push was not admitted: ${JSON.stringify(admitted)}`);
  }
  return median(times);
}

describe("admission cost against history", () => {
  test.runIf(report !== undefined)(
    "prints the push cost at 100, 1k, and 10k groups",
    async () => {
      const rows: Record<string, unknown>[] = [];
      for (const shape of ["plain", "nested", "text", "page"] as const) {
        for (const groups of [100, 1_000, 10_000]) {
          rows.push({
            shape,
            groups,
            ...(await pushed(shape, groups, 7)),
            admitMs: judged(shape, groups, 7),
          });
        }
      }
      writeFileSync(report ?? "", `${JSON.stringify(rows, null, 2)}\n`);
    },
    600_000,
  );

  test("judging a small group costs what it touches, not the history behind it", () => {
    for (const shape of ["plain", "nested", "text", "page"] as const) {
      const paged = shape === "text" || shape === "page";
      const small = paged ? 16 : 100;
      const large = paged ? 1_024 : 10_000;
      const few = examined(shape, small);
      const many = examined(shape, large);
      console.info(
        `cost matrix: admission ${shape} groups=${small} reads=${few} | groups=${large} reads=${many}`,
      );
      expect(many, shape).toBeLessThanOrEqual(Math.max(few, 1) * 2);
    }
  }, 120_000);

  test("a push is placed from the rows its laws name, never the field's history", async () => {
    for (const shape of ["plain", "nested", "text", "page"] as const) {
      expect((await pushed(shape, 256, 1)).folds, shape).toBe(0);
    }
  }, 120_000);
});
