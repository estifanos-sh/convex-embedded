import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { performance } from "node:perf_hooks";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import * as documents from "../../../../../convex/documents";
import { api } from "../../../../../convex/_generated/api.d";
import type { Id } from "../../../../../convex/_generated/dataModel.d";
import schema from "../../../../../convex/schema";
import { readDevtoolsBridge } from "../../../src/devtools/bridge";
import { getTimerTime } from "../../../src/lib/time";
import { ConvexEmbeddedClient } from "../../../src/node/client";
import type { EmbeddedMutationSettlement } from "../../../src/node/client";
import { sleep } from "./env.js";

/** What the settlement timer starts and stops on. Printed and embedded in every report. */
export const CAUSAL_TIMER_CONTRACT = [
  "latencyMs starts immediately before ConvexEmbeddedClient.mutation() is called and stops when the",
  "terminal EmbeddedMutationSettlement for that mutation arrives on the same client. It therefore",
  "includes local Convex handler execution, the Wasm CRDT intent, the local SQLite commit, the",
  "remote actor wake, the hosted embedded:push mutation (witnessAssert plus effectVerify plus effect",
  "append), every internal EMBEDDED_REBASE pull/re-run/re-push cycle, and the remote tick that",
  "publishes the settlement. localMs is the same start stopped when mutation() resolves, i.e. the",
  "optimistic local write alone. These numbers are NOT comparable with scripts/blocks.ts, which",
  "measures one ConvexHttpClient round trip against plain Convex tables and never enters the causal",
  "CRDT path.",
].join(" ");

const DOCUMENT_LIMIT = 512;
const SEED_TEXT = "seed";
const CONVERGE_TIMEOUT_MS = 60_000;

const status = makeFunctionReference<
  "query",
  Record<string, never>,
  { class: string; name: string; region: string | null }
>("benchmark:status");

interface CausalBenchOptions {
  backlogDepths: number[];
  hardLimitMs: number;
  operations: number;
  out?: string;
  rounds: number;
  seedBatch: number;
  targetMs: number;
  timeoutMs: number;
  writers: number[];
}

interface Distribution {
  maximum: number;
  mean: number;
  minimum: number;
  p50: number;
  p95: number;
  p99: number;
}

interface PushCounters {
  pushAccepted: number;
  pushAttempted: number;
  pushConflicts: number;
  pushFailed: number;
  pushRebases: number;
}

interface CausalCaseResult {
  backlogDepth: number;
  errorCodes: Record<string, number>;
  errors: string[];
  failures: number;
  latencyMs: Distribution;
  localMs: Distribution;
  operations: number;
  push: PushCounters;
  rebases: number;
  rebasesPerSettlement: number;
  samplesOverHardLimit: number;
  samplesOverTarget: number;
  settled: number;
  throughputPerSecond: number;
  wallMs: number;
  writers: number;
}

interface ServiceLevel {
  candidateCases: string[];
  hardLimitMs: number;
  passed: boolean;
  targetMs: number;
  violations: string[];
}

export interface CausalBenchReport {
  cases: Record<string, CausalCaseResult>;
  cleanup: { complete: boolean; removed: number };
  configuration: CausalBenchOptions & { rows: number };
  deployment: { class: string; name: string; region: string | null };
  generatedAt: string;
  measures: string;
  notes: string[];
  remoteErrors: string[];
  runId: string;
  setupAndRunMs: number;
  /** Present when the run could not complete; every case before it still carries real samples. */
  setupError?: string;
  slo: ServiceLevel;
}

interface Device {
  busy: boolean;
  /** Local document identity per benchmark row slug; a device never sees the deployment's IDs. */
  rowIds: Map<string, string>;
  client: ConvexEmbeddedClient;
  counters: PushCounters;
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

interface Row {
  id: Id<"documents">;
  slug: string;
}

type Splice = { base?: string; delete: number; index: number; insert: string };

/** Drive real ConvexEmbeddedClient fleets through the causal CRDT push path and score the result. */
export async function runCausalBench(
  remoteUrl: string,
  options: CausalBenchOptions,
): Promise<CausalBenchReport> {
  const startedAt = performance.now();
  const runId = `causal-${crypto.randomUUID()}`;
  const hosted = new ConvexHttpClient(remoteUrl);
  const deployment = await hosted.query(status, {});
  deploymentAssert(remoteUrl, deployment.name);

  const width = Math.max(...options.writers);
  const depths = [...options.backlogDepths].sort((left, right) => left - right);
  const watch = { limit: DOCUMENT_LIMIT, prefix: runId };
  const devices: Device[] = [];
  const rows: Row[] = [];
  const cases: Record<string, CausalCaseResult> = {};
  let removed = 0;
  let setupError: string | undefined;

  try {
    for (let index = 0; index < width; index += 1) devices.push(await deviceOpen(remoteUrl, index));
    for (const depth of depths) {
      const create = (suffix: string) =>
        rowCreate(devices[0]!, hosted, runId, suffix, options.timeoutMs);
      rows.push(await create(`${depth}-sequential`));
      rows.push(await create(`${depth}-same`));
      for (let writer = 0; writer < width; writer += 1) {
        rows.push(await create(`${depth}-different-${writer}`));
      }
    }
    for (const device of devices) {
      device.stops.push(device.client.watchQuery(api.documents.read, watch).onUpdate(() => {}));
    }
    await convergeAssert(devices, hosted, watch, rows.length);

    for (const depth of depths) {
      const sequentialRow = rowRead(rows, runId, `${depth}-sequential`);
      const sameRow = rowRead(rows, runId, `${depth}-same`);
      const differentRows = Array.from({ length: width }, (_, writer) =>
        rowRead(rows, runId, `${depth}-different-${writer}`),
      );
      await Promise.all(
        devices.map(async (device, writer) => {
          if (writer === 0) {
            await backlogSeed(device, sequentialRow, depth, options);
            await backlogSeed(device, sameRow, depth, options);
          }
          await backlogSeed(device, differentRows[writer]!, depth, options);
        }),
      );
      await convergeAssert(devices, hosted, watch, rows.length);

      cases[`crdt.sequential.d${depth}`] = await caseRun(
        devices.slice(0, 1),
        1,
        depth,
        options,
        async (record) => {
          for (let index = 0; index < options.operations; index += 1) {
            record(await spliceOne(devices[0]!, sequentialRow, one(index), options.timeoutMs));
          }
        },
      );
      await convergeAssert(devices, hosted, watch, rows.length);

      for (const writers of options.writers) {
        const fleet = devices.slice(0, writers);
        cases[`crdt.contention.same.w${writers}.d${depth}`] = await caseRun(
          fleet,
          writers,
          depth,
          options,
          async (record) => {
            for (let round = 0; round < options.rounds; round += 1) {
              for (const sample of await Promise.all(
                fleet.map((device, writer) =>
                  spliceOne(device, sameRow, one(writer), options.timeoutMs),
                ),
              )) {
                record(sample);
              }
            }
          },
        );
        await convergeAssert(devices, hosted, watch, rows.length);

        cases[`crdt.contention.different.w${writers}.d${depth}`] = await caseRun(
          fleet,
          writers,
          depth,
          options,
          async (record) => {
            for (let round = 0; round < options.rounds; round += 1) {
              for (const sample of await Promise.all(
                fleet.map((device, writer) =>
                  spliceOne(device, differentRows[writer]!, one(writer), options.timeoutMs),
                ),
              )) {
                record(sample);
              }
            }
          },
        );
        await convergeAssert(devices, hosted, watch, rows.length);
      }
    }
  } catch (error) {
    // A run that cannot reach the causal path is itself the result. Record why and still write the
    // artifact, rather than leaving an operator with nothing but a stack trace.
    setupError = message(error);
  } finally {
    for (const device of devices) {
      for (const stop of device.stops) stop();
      try {
        await device.client.close();
      } catch {
        // A close failure must not hide the report that the run already produced.
      }
      await rm(device.directory, { force: true, recursive: true });
    }
    for (const row of rows) {
      try {
        await hosted.mutation(api.documents.del, { id: row.id });
        removed += 1;
      } catch {
        // Leave the row behind rather than failing the run inside cleanup.
      }
    }
  }

  return {
    cases,
    cleanup: { complete: removed === rows.length, removed },
    configuration: { ...options, rows: rows.length },
    deployment,
    generatedAt: new Date().toISOString(),
    measures: CAUSAL_TIMER_CONTRACT,
    notes: [
      "Every writer is a real ConvexEmbeddedClient with its own SQLite store. A ConvexHttpClient cannot drive this path: hostedIntentCtx replaces every CRDT intent method with an EMBEDDED_UNSUPPORTED rejector, so only a client-authored effect reaches the component.",
      "backlogDepth is the number of splice effects appended to the field since its genesis with no compaction requested, so it is the exact length of the tail effectVerify re-imports once per effect.",
      "rebases come from the remote diagnostic tick counter pushRebases summed per case. EmbeddedMutationSettlement deliberately omits rebases because a rebase is an internal retry, so this counter is the only rebase signal.",
      "Each device keeps at most one outstanding mutation, so settlements correlate to mutations by per-device FIFO order.",
      "contention.different gives every writer its own row, so no two writers share a CRDT witness; it is the contention-free control for the same-field case.",
      "Splices target documents.title, which became the schema's CRDT text field; runs before that change spliced documents.body and keyed rows by title. The splice shape is identical, but every row now also carries an empty structural Loro body field that the pull enumerates, so these numbers are a new series and are not continuous with earlier artifacts.",
    ],
    remoteErrors: [...new Set(devices.flatMap((device) => device.remoteErrors))].slice(0, 10),
    runId,
    setupAndRunMs: performance.now() - startedAt,
    setupError,
    slo: serviceLevel(cases, options, setupError),
  };
}

async function deviceOpen(remoteUrl: string, index: number): Promise<Device> {
  const directory = await mkdtemp(join(tmpdir(), `embedded-causal-${index}-`));
  const client = new ConvexEmbeddedClient({
    modules: { documents },
    path: join(directory, "embedded.sqlite3"),
    schema,
    url: remoteUrl,
  });
  const device: Device = {
    busy: false,
    rowIds: new Map(),
    client,
    counters: {
      pushAccepted: 0,
      pushAttempted: 0,
      pushConflicts: 0,
      pushFailed: 0,
      pushRebases: 0,
    },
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
  const trace = process.env.EMBEDDED_CAUSAL_BENCH_TRACE === "1";
  device.stops.push(
    readDevtoolsBridge(client).subscribe((event) => {
      if (trace && (event.type === "remote" || event.type === "runtime")) {
        console.log(`device ${index} ${JSON.stringify(event)}`);
      }
      if (event.type !== "remote") return;
      if (event.error !== undefined) device.remoteErrors.push(event.error);
      const tick = event.tick;
      if (tick === undefined) return;
      device.counters.pushAccepted += tick.pushAccepted;
      device.counters.pushAttempted += tick.pushAttempted;
      device.counters.pushConflicts += tick.pushConflicts;
      device.counters.pushFailed += tick.pushFailed;
      device.counters.pushRebases += tick.pushRebases;
    }),
  );
  return device;
}

/**
 * Creates one benchmark row through a real client, then reads its authoritative identity back.
 *
 * The row is created by an embedded client rather than a ConvexHttpClient so that its CRDT field is
 * initialized by a client-authored effect, which is the only way this field is ever written.
 */
async function rowCreate(
  device: Device,
  hosted: ConvexHttpClient,
  prefix: string,
  suffix: string,
  timeoutMs: number,
): Promise<Row> {
  const slug = `${prefix}-${suffix}`;
  const sample = await run(
    device,
    () =>
      device.client.mutation(api.documents.write, {
        slug,
        title: SEED_TEXT,
        updatedAt: 0,
      }),
    timeoutMs,
  );
  if (!sample.settled) {
    throw new Error(
      `Causal benchmark could not create ${slug}: ${sample.code ?? "unknown"} ${sample.error ?? ""}`.trim(),
    );
  }
  const deadline = getTimerTime() + CONVERGE_TIMEOUT_MS;
  while (getTimerTime() < deadline) {
    const [row] = await hosted.query(api.documents.read, { limit: 1, prefix: slug });
    if (row) return { id: row._id, slug };
    await sleep(100);
  }
  throw new Error(`Causal benchmark row ${slug} never reached the deployment.`);
}

function rowRead(rows: Row[], prefix: string, suffix: string): Row {
  const row = rows.find((entry) => entry.slug === `${prefix}-${suffix}`);
  if (!row) throw new Error(`Causal benchmark row ${prefix}-${suffix} was never created.`);
  return row;
}

/** Append `depth` splice effects to one field, batching them into as few pushes as possible. */
async function backlogSeed(
  device: Device,
  row: Row,
  depth: number,
  options: CausalBenchOptions,
): Promise<void> {
  for (let done = 0; done < depth; done += options.seedBatch) {
    const size = Math.min(options.seedBatch, depth - done);
    const batch: Splice[] = Array.from({ length: size }, () => ({
      delete: 0,
      index: 0,
      insert: "s",
    }));
    const sample = await spliceMany(device, row, batch, options.timeoutMs);
    if (sample.settled) continue;
    throw new Error(
      `Causal benchmark could not seed backlog depth ${depth} on ${row.slug}: ${sample.code ?? "unknown"} ${sample.error ?? ""}`.trim(),
    );
  }
}

/**
 * Runs one splice mutation and waits for its terminal durable settlement.
 *
 * The waiter is queued before the mutation runs so a settlement landing during the local commit is
 * never missed, and a local throw or a timeout removes it again to keep the per-device FIFO aligned.
 */
async function run(
  device: Device,
  operation: () => Promise<unknown>,
  timeoutMs: number,
): Promise<Sample> {
  if (device.busy) throw new Error("Causal benchmark ran two concurrent mutations on one device.");
  device.busy = true;
  const startedAt = performance.now();
  let finish: (settlement: EmbeddedMutationSettlement | null) => void = () => {};
  const settled = new Promise<EmbeddedMutationSettlement | null>((resolve) => {
    finish = resolve;
  });
  const waiter = (settlement: EmbeddedMutationSettlement | null) => {
    finish(settlement);
  };
  device.waiters.push(waiter);
  const timer = setTimeout(() => waiterDelete(device, waiter), timeoutMs);
  try {
    let localMs = 0;
    try {
      await operation();
      localMs = performance.now() - startedAt;
    } catch (error) {
      waiterDelete(device, waiter);
      const latencyMs = performance.now() - startedAt;
      return {
        code: errorCode(error),
        error: message(error),
        latencyMs,
        localMs: latencyMs,
        settled: false,
      };
    }
    const settlement = await settled;
    const latencyMs = performance.now() - startedAt;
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

function spliceMany(
  device: Device,
  row: Row,
  splices: Splice[],
  timeoutMs: number,
): Promise<Sample> {
  const id = device.rowIds.get(row.slug);
  if (id === undefined) throw new Error(`Device has no local identity for ${row.slug}.`);
  return run(
    device,
    () => device.client.mutation(api.documents.write, { id: id as Id<"documents">, splices }),
    timeoutMs,
  );
}

function spliceOne(device: Device, row: Row, insert: string, timeoutMs: number): Promise<Sample> {
  return spliceMany(device, row, [{ delete: 0, index: 0, insert }], timeoutMs);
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

async function caseRun(
  devices: Device[],
  writers: number,
  backlogDepth: number,
  options: CausalBenchOptions,
  body: (record: (sample: Sample) => void) => Promise<void>,
): Promise<CausalCaseResult> {
  const before = countersRead(devices);
  const samples: Sample[] = [];
  const startedAt = performance.now();
  await body((sample) => samples.push(sample));
  const wallMs = performance.now() - startedAt;
  const push = countersDelta(before, countersRead(devices));
  const settled = samples.filter((sample) => sample.settled);
  const errorCodes: Record<string, number> = {};
  for (const sample of samples) {
    if (sample.code === undefined) continue;
    errorCodes[sample.code] = (errorCodes[sample.code] ?? 0) + 1;
  }
  return {
    backlogDepth,
    errorCodes,
    errors: [...new Set(samples.flatMap((sample) => (sample.error ? [sample.error] : [])))].slice(
      0,
      3,
    ),
    failures: samples.length - settled.length,
    latencyMs: distribution(settled.map((sample) => sample.latencyMs)),
    localMs: distribution(settled.map((sample) => sample.localMs)),
    operations: samples.length,
    push,
    rebases: push.pushRebases,
    rebasesPerSettlement: settled.length === 0 ? 0 : push.pushRebases / settled.length,
    samplesOverHardLimit: settled.filter((sample) => sample.latencyMs > options.hardLimitMs).length,
    samplesOverTarget: settled.filter((sample) => sample.latencyMs > options.targetMs).length,
    settled: settled.length,
    throughputPerSecond: wallMs === 0 ? 0 : (settled.length * 1000) / wallMs,
    wallMs,
    writers,
  };
}

function countersRead(devices: Device[]): PushCounters {
  return devices.reduce<PushCounters>(
    (total, device) => ({
      pushAccepted: total.pushAccepted + device.counters.pushAccepted,
      pushAttempted: total.pushAttempted + device.counters.pushAttempted,
      pushConflicts: total.pushConflicts + device.counters.pushConflicts,
      pushFailed: total.pushFailed + device.counters.pushFailed,
      pushRebases: total.pushRebases + device.counters.pushRebases,
    }),
    { pushAccepted: 0, pushAttempted: 0, pushConflicts: 0, pushFailed: 0, pushRebases: 0 },
  );
}

function countersDelta(before: PushCounters, after: PushCounters): PushCounters {
  return {
    pushAccepted: after.pushAccepted - before.pushAccepted,
    pushAttempted: after.pushAttempted - before.pushAttempted,
    pushConflicts: after.pushConflicts - before.pushConflicts,
    pushFailed: after.pushFailed - before.pushFailed,
    pushRebases: after.pushRebases - before.pushRebases,
  };
}

/** Blocks until every device's local title for every benchmark row equals the authoritative title. */
async function convergeAssert(
  devices: Device[],
  hosted: ConvexHttpClient,
  watch: { limit: number; prefix: string },
  expected: number,
): Promise<void> {
  const deadline = getTimerTime() + CONVERGE_TIMEOUT_MS;
  while (getTimerTime() < deadline) {
    const remote = await hosted.query(api.documents.read, watch);
    const authoritative = new Map(remote.map((row) => [row.slug, row.title]));
    if (authoritative.size === expected) {
      const local = await Promise.all(
        devices.map((device) => device.client.query(api.documents.read, watch)),
      );
      for (const [index, found] of local.entries()) {
        const device = devices[index]!;
        for (const row of found) device.rowIds.set(row.slug, row._id);
      }
      if (
        local.every(
          (found) =>
            found.length === expected &&
            found.every((row) => authoritative.get(row.slug) === row.title),
        )
      ) {
        return;
      }
    }
    await sleep(100);
  }
  const local = await Promise.all(
    devices.map((device) => device.client.query(api.documents.read, watch)),
  );
  const errors = [...new Set(devices.flatMap((device) => device.remoteErrors))].slice(0, 5);
  const remote = await hosted.query(api.documents.read, watch);
  throw new Error(
    `Causal benchmark devices did not converge on ${expected} rows under prefix ${watch.prefix}. Remote titles: ${JSON.stringify(remote.map((row) => [row.slug, row.title.length]))}. Local titles: ${JSON.stringify(local.map((rows) => rows.map((row) => [row.slug, row.title.length])))}. Remote errors: ${errors.join(" | ") || "none"}.`,
  );
}

function serviceLevel(
  cases: Record<string, CausalCaseResult>,
  options: CausalBenchOptions,
  setupError?: string,
): ServiceLevel {
  const candidateCases = Object.keys(cases);
  const violations = [
    ...(setupError === undefined ? [] : [`run did not complete: ${setupError}`]),
    ...(candidateCases.length === 0 ? ["no case produced a sample"] : []),
    ...candidateCases.flatMap((name) => {
      const result = cases[name]!;
      const details: string[] = [];
      if (result.failures > 0) details.push(`${result.failures} failed`);
      if (result.samplesOverTarget > 0) {
        details.push(`${result.samplesOverTarget}/${result.operations} over ${options.targetMs}ms`);
      }
      if (result.samplesOverHardLimit > 0) {
        details.push(
          `${result.samplesOverHardLimit}/${result.operations} over ${options.hardLimitMs}ms`,
        );
      }
      return details.length === 0 ? [] : [`${name}: ${details.join(", ")}`];
    }),
  ];
  return {
    candidateCases,
    hardLimitMs: options.hardLimitMs,
    passed: violations.length === 0,
    targetMs: options.targetMs,
    violations,
  };
}

function distribution(values: number[]): Distribution {
  if (values.length === 0) return { maximum: 0, mean: 0, minimum: 0, p50: 0, p95: 0, p99: 0 };
  const sorted = [...values].sort((left, right) => left - right);
  return {
    maximum: sorted.at(-1)!,
    mean: sorted.reduce((total, value) => total + value, 0) / sorted.length,
    minimum: sorted[0]!,
    p50: percentile(sorted, 0.5),
    p95: percentile(sorted, 0.95),
    p99: percentile(sorted, 0.99),
  };
}

function percentile(sorted: number[], value: number): number {
  return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * value) - 1)]!;
}

function one(index: number): string {
  return String.fromCharCode(97 + (index % 26));
}

function errorCode(error: unknown): string {
  return /\b(EMBEDDED_[A-Z_]+)\b/.exec(message(error))?.[1] ?? "EMBEDDED_LOCAL_ERROR";
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function deploymentAssert(remoteUrl: string, name: string): void {
  if (!new URL(remoteUrl).hostname.startsWith(`${name}.`)) {
    throw new Error(`deployment ${name} does not match ${remoteUrl}`);
  }
}
