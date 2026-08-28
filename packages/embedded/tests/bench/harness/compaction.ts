import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import * as documents from "../../../../../convex/documents";
import { api } from "../../../../../convex/_generated/api.d";
import type { Id } from "../../../../../convex/_generated/dataModel.d";
import schema from "../../../../../convex/schema";
import { readDevtoolsBridge } from "../../../src/devtools/bridge";
import { getTimerTime } from "../../../src/lib/time.js";
import { ConvexEmbeddedClient } from "../../../src/node/client";
import type { EmbeddedMutationSettlement } from "../../../src/node/client";
import { sleep } from "./env.js";

interface Metrics {
  bytesRead: { remaining: number; used: number };
  bytesWritten: { remaining: number; used: number };
  databaseQueries: { remaining: number; used: number };
  documentsRead: { remaining: number; used: number };
  documentsWritten: { remaining: number; used: number };
}

export const materializeCost = makeFunctionReference<
  "query",
  { rowId: string; field: string; repeat?: number },
  { length: number; metrics: Metrics; repeat: number }
>("measure:materializeCost");

export const cursorRead = makeFunctionReference<
  "query",
  { rowId: string },
  {
    checkpoint: null | { bytes?: number; state: string };
    cursor: string | null;
    epoch: number | null;
    metrics: Metrics;
  }
>("measure:cursorRead");

export interface Device {
  busy: boolean;
  client: ConvexEmbeddedClient;
  directory: string;
  remoteErrors: string[];
  stops: Array<() => void>;
  waiters: Array<(settlement: EmbeddedMutationSettlement | null) => void>;
}

interface Sample {
  code?: string;
  error?: string;
  latencyMs: number;
  localMs: number;
  settled: boolean;
}

export interface Row {
  hostedId: Id<"documents">;
  localId: string;
  slug: string;
}

export async function deviceOpen(remoteUrl: string, index: number): Promise<Device> {
  const directory = await mkdtemp(join(tmpdir(), `embedded-compaction-${index}-`));
  const client = new ConvexEmbeddedClient({
    modules: { documents },
    path: join(directory, "embedded.sqlite3"),
    schema,
    url: remoteUrl,
  });
  const device: Device = {
    busy: false,
    client,
    directory,
    remoteErrors: [],
    stops: [],
    waiters: [],
  };
  await client.open();
  device.stops.push(
    client.subscribeToMutationSettlements((settlement) => {
      device.waiters.shift()?.(settlement);
    }),
  );
  device.stops.push(
    readDevtoolsBridge(client).subscribe((event) => {
      if (event.type === "remote" && event.error !== undefined) {
        device.remoteErrors.push(event.error);
      }
    }),
  );
  return device;
}

export async function deviceClose(device: Device): Promise<void> {
  for (const stop of device.stops) stop();
  try {
    await device.client.close();
  } catch {
    // A close failure must not hide the measurements already taken.
  }
  await rm(device.directory, { force: true, recursive: true });
}

async function run(
  device: Device,
  operation: () => Promise<unknown>,
  timeoutMs: number,
): Promise<Sample> {
  if (device.busy) throw new Error("Two concurrent mutations on one device.");
  device.busy = true;
  const startedAt = getTimerTime();
  let finish: (settlement: EmbeddedMutationSettlement | null) => void = () => {};
  const settled = new Promise<EmbeddedMutationSettlement | null>((resolve) => {
    finish = resolve;
  });
  const waiter = (settlement: EmbeddedMutationSettlement | null) => finish(settlement);
  device.waiters.push(waiter);
  const timer = setTimeout(() => waiterDelete(device, waiter), timeoutMs);
  try {
    let localMs = 0;
    try {
      await operation();
      localMs = getTimerTime() - startedAt;
    } catch (error) {
      waiterDelete(device, waiter);
      const latencyMs = getTimerTime() - startedAt;
      return {
        code: errorCode(error),
        error: message(error),
        latencyMs,
        localMs: latencyMs,
        settled: false,
      };
    }
    const settlement = await settled;
    const latencyMs = getTimerTime() - startedAt;
    if (settlement === null) {
      return { code: "EMBEDDED_SETTLEMENT_TIMEOUT", latencyMs, localMs, settled: false };
    }
    if (settlement.outcome === "applied") return { latencyMs, localMs, settled: true };
    return { code: settlement.code, latencyMs, localMs, settled: false };
  } finally {
    clearTimeout(timer);
    device.busy = false;
  }
}

function waiterDelete(
  device: Device,
  waiter: (settlement: EmbeddedMutationSettlement | null) => void,
): void {
  const at = device.waiters.indexOf(waiter);
  if (at === -1) return;
  device.waiters.splice(at, 1);
  waiter(null);
}

/** Seeds one row whose CRDT text field (`title`) the splice curves then grow. */
export async function rowCreate(
  device: Device,
  hosted: ConvexHttpClient,
  slug: string,
  timeoutMs: number,
): Promise<Row> {
  const sample = await run(
    device,
    () =>
      device.client.mutation(api.documents.write, {
        slug,
        title: "seed",
        updatedAt: 0,
      }),
    timeoutMs,
  );
  if (!sample.settled) {
    throw new Error(`Could not create ${slug}: ${sample.code ?? "unknown"} ${sample.error ?? ""}`);
  }
  const deadline = getTimerTime() + 60_000;
  let hostedId: Id<"documents"> | undefined;
  while (getTimerTime() < deadline) {
    const [row] = await hosted.query(api.documents.read, { limit: 1, prefix: slug });
    if (row) {
      hostedId = row._id;
      break;
    }
    await sleep(100);
  }
  if (!hostedId) throw new Error(`Row ${slug} never reached the deployment.`);
  const [local] = await device.client.query(api.documents.read, { limit: 1, prefix: slug });
  if (!local) throw new Error(`Row ${slug} is not visible locally.`);
  return { hostedId, localId: local._id, slug };
}

export function spliceMany(
  device: Device,
  row: Row,
  count: number,
  insert: string,
  timeoutMs: number,
): Promise<Sample> {
  const splices = Array.from({ length: count }, () => ({ delete: 0, index: 0, insert }));
  return run(
    device,
    () =>
      device.client.mutation(api.documents.write, {
        id: row.localId as Id<"documents">,
        splices,
      }),
    timeoutMs,
  );
}

function errorCode(error: unknown): string {
  return /\b(EMBEDDED_[A-Z_]+)\b/.exec(message(error))?.[1] ?? "EMBEDDED_LOCAL_ERROR";
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
