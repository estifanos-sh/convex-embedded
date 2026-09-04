import { describe, expect, it } from "vitest";

import { convexToJson, jsonToConvex, type Value } from "convex/values";

/**
 * Executable pricing model for the explicit collection call COLLECTION.md §S settled and §16 left
 * open on the API side: "explicit, idempotent, paged, cron-composable, never self-scheduled",
 * modelled on `rev.remove({ numItems })` — but never priced against how Convex executes.
 *
 * Four questions, each answered by a model or a measurement rather than an assertion:
 *
 * 1. What one boundary crossing costs. The halves that run in this process — `convexToJson` /
 *    `jsonToConvex` on the argument and return shapes — are measured against the installed
 *    convex@1.45.0. The halves that run in the deployment (subtransaction environment setup,
 *    validator evaluation, OCC bookkeeping, and the scheduler hop between top-level pages) are
 *    NOT measurable from here and are marked as such.
 * 2. Which transaction budget binds a page, calibrated from the one instrumented removal
 *    transaction the corpus holds (law:crdt-native-schema-v1's 64-node removal: 193 documents
 *    read, 34 written), under the Convex 1.45 budgets protocol.ts already encodes
 *    (16 MiB read/write, 4096 database queries).
 * 3. Whether the round-trip count is proportional to history or to the newly collectable delta,
 *    for a first collection and for steady state, under a durable component-owned cursor.
 * 4. Whether a collection page and a live push share OCC keys, by enumerating the key classes
 *    law:crdt-physical-node-lifetimes gives each side.
 *
 * Research only: not a corpus subject, pins no law. Do not modify COLLECTION.md from this file.
 */

// ---------------------------------------------------------------------------
// 1 · The boundary halves measurable from this process
// ---------------------------------------------------------------------------

/** The recommended argument shape (law:facade-arguments — one flat object; law:id-argument-names). */
const collectArgs = {
  table: "documents",
  rowId: "documents|0123456789abcdef0123456789abcdef",
  field: "body",
  revId: "rev_0123456789abcdef0123456789abcdef",
  numItems: 1024,
};

/** The recommended return shape: rev.remove's isDone plus the progress §S property 4 demands. */
const collectResult = {
  isDone: false,
  collected: { items: 1024, bytes: 4_194_304 },
};

function measureCrossingMicros(value: Record<string, Value>, iterations: number): number {
  const start = performance.now();
  for (let index = 0; index < iterations; index += 1) {
    jsonToConvex(convexToJson(value));
  }
  return ((performance.now() - start) / iterations) * 1000;
}

describe("the client-side halves of one component crossing are noise", () => {
  it("serializes the collect argument object in well under a millisecond", () => {
    const bytes = JSON.stringify(convexToJson(collectArgs)).length;
    expect(bytes).toBeLessThan(512);
    const micros = measureCrossingMicros(collectArgs, 10_000);
    expect(micros).toBeLessThan(250);
  });

  it("serializes the collect return object in well under a millisecond", () => {
    const bytes = JSON.stringify(convexToJson(collectResult)).length;
    expect(bytes).toBeLessThan(256);
    const micros = measureCrossingMicros(collectResult, 10_000);
    expect(micros).toBeLessThan(250);
  });

  it("round-trips both shapes exactly, so the boundary adds no translation risk", () => {
    expect(jsonToConvex(convexToJson(collectArgs))).toEqual(collectArgs);
    expect(jsonToConvex(convexToJson(collectResult))).toEqual(collectResult);
  });
});

// ---------------------------------------------------------------------------
// 2 · Which budget binds one page
// ---------------------------------------------------------------------------

/**
 * Convex 1.45 per-transaction budgets, as this repo already encodes them:
 * CONVEX_TRANSACTION_BYTES in packages/embedded/src/component/protocol.ts, and the databaseQueries
 * metric getTransactionMetrics() reports (node_modules/convex/dist/esm-types/server/meta.d.ts).
 */
const TRANSACTION_BYTES = 16 * 1024 * 1024;
const TRANSACTION_QUERIES = 4096;
/** protocol.ts precedent: leave a quarter for wrapper overhead and the call's own bookkeeping. */
const BUDGET_FRACTION = 3 / 4;

/**
 * Access constants per collected logical-node version, calibrated from the instrumented 64-node
 * removal transaction in law:crdt-native-schema-v1 (193 documents read / 34 written / one cursor
 * read and write per page): 64 logical-version reads + 64 current-version reads + 64 root-pin
 * documents ≈ 3 indexed reads per item, and ≈ 0.5 document writes per item.
 */
const READS_PER_ITEM = 193 / 64;
const RANGES_PER_ITEM = 3;
const WRITES_PER_ITEM = 34 / 64;

/** Codec-one node sizes (law:crdt-page-codec-v1): 4 KiB directory target … 32 KiB hot-page max. */
const NODE_BYTES_TYPICAL = 4 * 1024;
const NODE_BYTES_MAX = 32 * 1024;

function pageCeiling(avgNodeBytes: number): {
  byRanges: number;
  byReadBytes: number;
  binding: number;
} {
  const byRanges = Math.floor((TRANSACTION_QUERIES * BUDGET_FRACTION) / RANGES_PER_ITEM);
  const byReadBytes = Math.floor(
    (TRANSACTION_BYTES * BUDGET_FRACTION) / (READS_PER_ITEM * avgNodeBytes),
  );
  return { byRanges, byReadBytes, binding: Math.min(byRanges, byReadBytes) };
}

describe("the per-call work bound, derived rather than hoped", () => {
  it("ranges and bytes bind together near one thousand items at typical node sizes", () => {
    const ceiling = pageCeiling(NODE_BYTES_TYPICAL);
    expect(ceiling.byRanges).toBe(1024);
    expect(ceiling.byReadBytes).toBe(1018);
    expect(ceiling.binding).toBe(1018);
  });

  it("bytes bind at worst-case 32 KiB pages, and headroom sizing is what notices", () => {
    const ceiling = pageCeiling(NODE_BYTES_MAX);
    expect(ceiling.byReadBytes).toBeLessThan(ceiling.byRanges);
    expect(ceiling.binding).toBe(127);
  });

  it("write volume never binds before reads do", () => {
    const worstWriteBytes = pageCeiling(NODE_BYTES_MAX).binding * WRITES_PER_ITEM * NODE_BYTES_MAX;
    expect(worstWriteBytes).toBeLessThan(TRANSACTION_BYTES * BUDGET_FRACTION);
  });

  it("a fixed numItems in the byte-blind unit wastes round trips or blows the budget", () => {
    // numItems=64 (the rev.remove fixture page) under typical nodes uses ~6% of the range budget:
    const usedRanges = 64 * RANGES_PER_ITEM;
    expect(usedRanges / (TRANSACTION_QUERIES * BUDGET_FRACTION)).toBeLessThan(0.07);
    // while numItems=1024 under worst-case nodes would read past the byte budget:
    const wouldRead = 1024 * READS_PER_ITEM * NODE_BYTES_MAX;
    expect(wouldRead).toBeGreaterThan(TRANSACTION_BYTES * BUDGET_FRACTION);
  });
});

// ---------------------------------------------------------------------------
// 3 · Round-trip count: history-proportional only once, delta-proportional after
// ---------------------------------------------------------------------------

interface FieldModel {
  /** logical-node versions closed under a pin, in cut order — the collectable population */
  collectable: number[];
  /** durable component-owned cursor: index of the next uncollected version (rev.remove precedent) */
  cursor: number;
}

function collectPage(field: FieldModel, ceiling: number): { isDone: boolean; items: number } {
  const items = Math.min(ceiling, field.collectable.length - field.cursor);
  field.cursor += items;
  return { isDone: field.cursor === field.collectable.length, items };
}

function driveToDone(field: FieldModel, ceiling: number): number {
  let calls = 0;
  for (;;) {
    calls += 1;
    if (collectPage(field, ceiling).isDone) return calls;
  }
}

describe("call count is bounded by the collectable delta, not by history", () => {
  it("first collection on a long-lived field is ceil(garbage / pageCeiling)", () => {
    const garbage = 1_000_000;
    const field: FieldModel = {
      collectable: Array.from({ length: garbage }, (_, i) => i),
      cursor: 0,
    };
    const calls = driveToDone(field, 1024);
    expect(calls).toBe(Math.ceil(garbage / 1024));
    expect(calls).toBe(977);
  });

  it("steady state scans only versions closed since the last collection", () => {
    const field: FieldModel = { collectable: Array.from({ length: 4096 }, (_, i) => i), cursor: 0 };
    driveToDone(field, 1024);
    const delta = 300;
    for (let i = 0; i < delta; i += 1) field.collectable.push(4096 + i);
    const steadyCalls = driveToDone(field, 1024);
    expect(steadyCalls).toBe(1);
    // Work was proportional to delta because the durable cursor never re-walks collected ground.
    expect(field.cursor).toBe(4096 + delta);
  });

  it("a finished collection re-called is an idempotent no-op, so cron retries are free", () => {
    const field: FieldModel = { collectable: [0, 1, 2], cursor: 0 };
    driveToDone(field, 1024);
    const again = collectPage(field, 1024);
    expect(again).toEqual({ isDone: true, items: 0 });
  });

  it("a crash between pages loses no progress: the cursor is durable, not caller-carried", () => {
    const field: FieldModel = { collectable: Array.from({ length: 2500 }, (_, i) => i), cursor: 0 };
    collectPage(field, 1024);
    const resumed = { ...field };
    const calls = driveToDone(resumed, 1024);
    expect(calls).toBe(2);
    expect(1 + calls).toBe(Math.ceil(2500 / 1024));
  });
});

// ---------------------------------------------------------------------------
// 4 · OCC key classes: interior pages against a live push
// ---------------------------------------------------------------------------

/**
 * Row/range classes from law:crdt-physical-node-lifetimes and law:crdt-feed-order. A live push
 * creates new rows (no conflict surface) and replaces CURRENT logical-node versions; interior
 * collection pages read and delete CLOSED versions strictly below a retired cut. The two meet only
 * where a class appears in both sets.
 */
const livePushTouches = new Set([
  "feedEntry:new",
  "actorClock:newNodes",
  "currentVersion:stateRootPath",
  "currentVersion:orderRootPath",
  "settlement:new",
  "range:retentionPinCutAtOrAfterFrom", // the COW's pin-cut range read
]);

const interiorCollectPageTouches = new Set([
  "cursor:removalOwned",
  "closedVersion:belowRetiredCut",
  "range:logicalVersionIntervalBelowCut",
]);

const publicationPageTouches = new Set([
  "cursor:removalOwned",
  "currentVersion:stateRootPath",
  "currentVersion:orderRootPath",
  "rootPin:retiredOwner",
]);

const revCreateTouches = new Set(["rootPin:insert", "range:retentionPinCutAtOrAfterFrom"]);

function intersects(a: Set<string>, b: Set<string>): string[] {
  return [...a].filter((k) => b.has(k));
}

describe("contention lives in one bounded transaction, not in the paged walk", () => {
  it("an interior collection page shares no key class with a live push", () => {
    expect(intersects(interiorCollectPageTouches, livePushTouches)).toEqual([]);
  });

  it("only the final publication page contends with a concurrent push, on the root paths", () => {
    expect(intersects(publicationPageTouches, livePushTouches)).toEqual([
      "currentVersion:stateRootPath",
      "currentVersion:orderRootPath",
    ]);
  });

  it("a concurrent rev.create conflicts with the push's pin-cut range read by design, not with the walk", () => {
    expect(intersects(revCreateTouches, livePushTouches)).toEqual([
      "range:retentionPinCutAtOrAfterFrom",
    ]);
    expect(intersects(revCreateTouches, interiorCollectPageTouches)).toEqual([]);
  });
});
