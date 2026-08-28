import { ConvexHttpClient } from "convex/browser";
import { test } from "vite-plus/test";

import { hostedRemoteUrl } from "../../../../config/env.js";
import { api } from "../../../../convex/_generated/api";
import {
  cursorRead,
  deviceClose,
  deviceOpen,
  materializeCost,
  rowCreate,
  spliceMany,
} from "./harness/compaction.js";
import type { Device, Row } from "./harness/compaction.js";

const MODE = process.env.EMBEDDED_COMPACTION_MODE ?? "push";
const TAILS = list(process.env.EMBEDDED_COMPACTION_TAILS, [0, 100, 500, 1000, 2000]);
const BUDGET = number(process.env.EMBEDDED_COMPACTION_BUDGET, 8_000);
const MAX_BATCH = number(process.env.EMBEDDED_COMPACTION_MAX_BATCH, 64);
const TIMEOUT_MS = number(process.env.EMBEDDED_COMPACTION_TIMEOUT_MS, 180_000);
const BUDGET_MS = number(process.env.EMBEDDED_COMPACTION_BUDGET_MS, 3_600_000);

function list(raw: string | undefined, fallback: number[]): number[] {
  if (!raw) return fallback;
  return raw
    .split(",")
    .map((part) => Number(part.trim()))
    .filter((value) => Number.isFinite(value));
}

function number(raw: string | undefined, fallback: number): number {
  const value = Number(raw);
  return Number.isFinite(value) && raw !== undefined && raw !== "" ? value : fallback;
}

function emit(record: unknown): void {
  console.log(`RESULT ${JSON.stringify(record)}`);
}

test.skipIf(process.env.EMBEDDED_BENCH_COMPACTION !== "1")(
  "compaction cost curves",
  async () => {
    const remoteUrl = hostedRemoteUrl();
    if (!remoteUrl) throw new Error("Set VITE_CONVEX_URL in the root .env.local.");
    const hosted = new ConvexHttpClient(remoteUrl);
    const runId = `compaction-${crypto.randomUUID().slice(0, 8)}`;
    console.log(`mode=${MODE} runId=${runId} budget=${BUDGET} maxBatch=${MAX_BATCH}`);
    const devices: Device[] = [];
    const rows: Row[] = [];
    try {
      if (MODE === "push") await pushCurve(remoteUrl, hosted, runId, devices, rows);
      else if (MODE === "batch") await batchCliff(remoteUrl, hosted, runId, devices, rows);
      else throw new Error(`unknown mode ${MODE}`);
    } finally {
      for (const device of devices) {
        if (device.remoteErrors.length > 0) {
          emit({ kind: "remoteErrors", errors: [...new Set(device.remoteErrors)].slice(0, 6) });
        }
        await deviceClose(device);
      }
      for (const row of rows) {
        try {
          await hosted.mutation(api.documents.del, { id: row.hostedId });
        } catch (error) {
          console.log(`cleanup failed for ${row.slug}: ${String(error)}`);
        }
      }
    }
  },
  BUDGET_MS,
);

async function tailRead(hosted: ConvexHttpClient, row: Row): Promise<number> {
  const state = await hosted.query(cursorRead, { rowId: row.hostedId });
  return state.cursor === null ? 0 : Number(state.cursor);
}

/** Grow one field to `target` total effects, shrinking the batch so one push stays under budget. */
async function grow(
  device: Device,
  row: Row,
  from: number,
  target: number,
): Promise<{ tail: number; failure?: { batch: number; code?: string; error?: string } }> {
  let tail = from;
  while (tail < target) {
    const batch = Math.max(
      1,
      Math.min(MAX_BATCH, target - tail, Math.floor(BUDGET / Math.max(tail, 1))),
    );
    const sample = await spliceMany(device, row, batch, "s", TIMEOUT_MS);
    if (!sample.settled) {
      return { tail, failure: { batch, code: sample.code, error: sample.error } };
    }
    tail += batch;
  }
  return { tail };
}

async function pushCurve(
  remoteUrl: string,
  hosted: ConvexHttpClient,
  runId: string,
  devices: Device[],
  rows: Row[],
): Promise<void> {
  const device = await deviceOpen(remoteUrl, 0);
  devices.push(device);
  const row = await rowCreate(device, hosted, `${runId}-push`, TIMEOUT_MS);
  rows.push(row);
  let tail = await tailRead(hosted, row);
  emit({ kind: "start", tail });
  for (const target of TAILS) {
    const grown = await grow(device, row, tail, target);
    tail = grown.tail;
    if (grown.failure) {
      emit({ kind: "cliff", phase: "grow", tail, ...grown.failure });
      break;
    }
    const probe = await spliceMany(device, row, 1, "p", TIMEOUT_MS);
    const cost = await hosted.query(materializeCost, { rowId: row.hostedId, field: "title" });
    const observed = await tailRead(hosted, row);
    emit({
      kind: "push",
      target,
      tailBefore: tail,
      tailAfter: observed,
      settled: probe.settled,
      code: probe.code,
      error: probe.error,
      pushMs: Math.round(probe.latencyMs),
      localMs: Math.round(probe.localMs),
      readDocs: cost.metrics.documentsRead.used,
      readBytes: cost.metrics.bytesRead.used,
      queries: cost.metrics.databaseQueries.used,
      length: cost.length,
    });
    if (!probe.settled) {
      emit({ kind: "cliff", phase: "probe", tail, code: probe.code, error: probe.error });
      break;
    }
    tail = observed;
  }
}

/** Escalate the effect count inside one push at a fixed tail until the transaction refuses it. */
async function batchCliff(
  remoteUrl: string,
  hosted: ConvexHttpClient,
  runId: string,
  devices: Device[],
  rows: Row[],
): Promise<void> {
  const [target = 1_000, ...batches] = TAILS;
  const device = await deviceOpen(remoteUrl, 0);
  devices.push(device);
  const row = await rowCreate(device, hosted, `${runId}-batch`, TIMEOUT_MS);
  rows.push(row);
  const grown = await grow(device, row, await tailRead(hosted, row), target);
  if (grown.failure) {
    emit({ kind: "growFailure", target, ...grown.failure });
    return;
  }
  for (const batch of batches) {
    const tail = await tailRead(hosted, row);
    const sample = await spliceMany(device, row, batch, "b", TIMEOUT_MS);
    const after = await tailRead(hosted, row);
    emit({
      kind: "batch",
      tail,
      batch,
      effectReads: batch * tail + (batch * (batch - 1)) / 2,
      settled: sample.settled,
      code: sample.code,
      error: sample.error,
      pushMs: Math.round(sample.latencyMs),
      tailAfter: after,
      remote: [...new Set(device.remoteErrors)].slice(-2),
    });
    if (!sample.settled) break;
  }
}
