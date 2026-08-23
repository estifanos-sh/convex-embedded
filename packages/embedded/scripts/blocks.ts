import { randomUUID } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { performance } from "node:perf_hooks";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { LoroDoc } from "loro-crdt";

import { benchValue } from "./benchargs.ts";

type Metric = { remaining: number; used: number };
type Metrics = {
  bytesRead: Metric;
  bytesWritten: Metric;
  databaseQueries: Metric;
  documentsRead: Metric;
  documentsWritten: Metric;
  functionsScheduled: Metric;
  scheduledFunctionArgsBytes: Metric;
};
type Measured = { metrics: Metrics };
type Block = { blockId: string; order: number; projection: string; revision: number };
type CaseResult = {
  errors: string[];
  failures: number;
  latencyMs: Distribution;
  operations: number;
  samplesOverHardLimit: number;
  samplesOverTarget: number;
  transaction: Record<string, { maximum: number; mean: number }>;
};
type PaginationResult<T> = {
  continueCursor: string;
  isDone: boolean;
  page: T[];
  pageStatus?: "SplitRecommended" | "SplitRequired" | null;
  splitCursor?: string | null;
};
type ServiceLevel = {
  candidateCases: string[];
  hardLimitMs: number;
  passed: boolean;
  targetMs: number;
  violations: string[];
};
type Distribution = {
  maximum: number;
  mean: number;
  minimum: number;
  p50: number;
  p95: number;
  p99: number;
};

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const options = {
  blockBytes: integerArg("--block-bytes", 2048, 128, 131_072),
  blocks: integerArg("--blocks", 100, 1, 1024),
  contentionOperations: integerArg("--contention-operations", 100, 10, 5000),
  iterations: integerArg("--iterations", 20, 1, 500),
  hardLimitMs: integerArg("--hard-limit-ms", 1000, 1, 60_000),
  limitBlocks: integerArg("--limit-blocks", 0, 0, 1024),
  pageBlocks: integerArg("--page-blocks", 32, 1, 1024),
  pageBytes: integerArg("--page-bytes", 196_608, 1024, 16_777_216),
  targetMs: integerArg("--target-ms", 300, 1, 60_000),
  updateRows: integerArg("--update-rows", 256, 1, 1024),
  warmups: integerArg("--warmups", 2, 0, 20),
  writers: integerArg("--writers", 10, 1, 100),
};
if (options.hardLimitMs < options.targetMs) {
  throw new Error("--hard-limit-ms must be greater than or equal to --target-ms");
}
const contentionRounds = Math.max(3, Math.ceil(options.contentionOperations / options.writers));
const runId = `blocks-${randomUUID()}`;
const documentId = "document";
const remoteUrl = requiredUrl();
const client = new ConvexHttpClient(remoteUrl);
const writerClients = Array.from(
  { length: options.writers },
  () => new ConvexHttpClient(remoteUrl),
);

const status = makeFunctionReference<
  "query",
  Record<string, never>,
  { class: string; name: string; region: string | null }
>("benchmark:status");
const documentCreate = makeFunctionReference<
  "mutation",
  { documentId: string; projection: string; revision: number; runId: string },
  { id: string; metrics: Metrics }
>("benchmark:documentCreate");
const documentRead = makeFunctionReference<
  "query",
  { documentId: string; runId: string },
  { metrics: Metrics; projection: string; revision: number }
>("benchmark:documentRead");
const documentUpdate = makeFunctionReference<
  "mutation",
  { id: string; projection: string; revision: number },
  Measured
>("benchmark:documentUpdate");
const blocksCreate = makeFunctionReference<
  "mutation",
  { blocks: Block[]; documentId: string; runId: string },
  { ids: string[]; metrics: Metrics }
>("benchmark:blocksCreate");
const blocksRead = makeFunctionReference<
  "query",
  { documentId: string; limit: number; runId: string },
  { blocks: (Block & { id: string })[]; metrics: Metrics }
>("benchmark:blocksRead");
const blocksPage = makeFunctionReference<
  "query",
  {
    documentId: string;
    paginationOpts: {
      cursor: string | null;
      maximumBytesRead?: number;
      maximumRowsRead?: number;
      numItems: number;
    };
    runId: string;
  },
  { metrics: Metrics; result: PaginationResult<Block & { id: string }> }
>("benchmark:blocksPage");
const blockUpdate = makeFunctionReference<
  "mutation",
  { id: string; projection: string; revision: number },
  Measured
>("benchmark:blockUpdate");
const updateCreate = makeFunctionReference<
  "mutation",
  { blockId: string; bytes: ArrayBuffer; documentId: string; runId: string; updateId: string },
  { id: string; metrics: Metrics }
>("benchmark:updateCreate");
const updatesCreate = makeFunctionReference<
  "mutation",
  {
    blockId: string;
    documentId: string;
    runId: string;
    updates: { bytes: ArrayBuffer; updateId: string }[];
  },
  { metrics: Metrics; written: number }
>("benchmark:updatesCreate");
const updatesRead = makeFunctionReference<
  "query",
  { blockId: string; limit: number; runId: string },
  { metrics: Metrics; updates: { bytes: ArrayBuffer; updateId: string }[] }
>("benchmark:updatesRead");
const remove = makeFunctionReference<
  "mutation",
  { limit: number; runId: string },
  { done: boolean; metrics: Metrics; removed: number }
>("benchmark:remove");

const report = await run();
const output = resolve(
  packageDir,
  benchValue(args, "--out") ??
    `tests/bench/.out/blocks-${new Date().toISOString().replaceAll(":", "-")}.json`,
);
mkdirSync(dirname(output), { recursive: true });
writeFileSync(output, `${JSON.stringify(report, null, 2)}\n`);
print(report.cases, report.slo, output);
if (!report.slo.passed) process.exitCode = 1;

async function run() {
  const deployment = await client.query(status, {});
  verifyDeployment(deployment.name);
  const blocks = Array.from({ length: options.blocks }, (_, index) => makeBlock(index, 0));
  const bodies = blocks.map((entry) => JSON.parse(entry.projection));
  const projections = Array.from(
    { length: options.iterations + options.writers + options.warmups + 2 },
    (_, revision) => JSON.stringify({ content: bodies, revision, type: "doc" }),
  );
  const updateCount =
    options.updateRows + options.iterations + (contentionRounds + 1) * options.writers;
  const loroUpdates = makeLoroUpdates(updateCount);
  const cases: Record<string, CaseResult> = {};
  const setupStarted = performance.now();
  let documentRow = "";
  let blockRows: string[] = [];
  let removed = 0;
  let cleanupComplete = false;
  let limitProbe:
    | {
        blockRows: { error: string | null; latencyMs: number; succeeded: boolean };
        documentBytes: number;
        monolith: { error: string | null; latencyMs: number; succeeded: boolean };
      }
    | undefined;

  try {
    const created = await client.mutation(documentCreate, {
      documentId,
      projection: projections[0]!,
      revision: 0,
      runId,
    });
    documentRow = created.id;
    for (let offset = 0; offset < blocks.length; offset += 128) {
      const result = await client.mutation(blocksCreate, {
        blocks: blocks.slice(offset, offset + 128),
        documentId,
        runId,
      });
      blockRows.push(...result.ids);
    }
    for (let offset = 0; offset < options.updateRows; offset += 256) {
      await client.mutation(updatesCreate, {
        blockId: blocks[0]!.blockId,
        documentId,
        runId,
        updates: loroUpdates
          .slice(offset, Math.min(offset + 256, options.updateRows))
          .map((bytes, index) => ({
            bytes,
            updateId: updateId(offset + index),
          })),
      });
    }

    for (let index = 0; index < options.warmups; index += 1) {
      await client.mutation(documentUpdate, {
        id: documentRow,
        projection: projections[index + 1]!,
        revision: index + 1,
      });
      await client.mutation(blockUpdate, {
        id: blockRows[0]!,
        projection: makeBlock(0, index + 1).projection,
        revision: index + 1,
      });
    }

    cases["write.monolith.sequential"] = await sequential(options.iterations, (index) =>
      client.mutation(documentUpdate, {
        id: documentRow,
        projection: projections[options.warmups + index + 1]!,
        revision: options.warmups + index + 1,
      }),
    );
    cases["write.block.sequential"] = await sequential(options.iterations, (index) =>
      client.mutation(blockUpdate, {
        id: blockRows[0]!,
        projection: makeBlock(0, options.warmups + index + 1).projection,
        revision: options.warmups + index + 1,
      }),
    );
    cases["write.update.sequential"] = await sequential(options.iterations, (index) =>
      client.mutation(updateCreate, {
        blockId: blocks[0]!.blockId,
        bytes: loroUpdates[options.updateRows + index]!,
        documentId,
        runId,
        updateId: updateId(options.updateRows + index),
      }),
    );
    cases["read.monolith"] = await sequential(options.iterations, () =>
      client.query(documentRead, { documentId, runId }),
    );
    cases["read.blocks"] = await sequential(options.iterations, () =>
      client.query(blocksRead, { documentId, limit: options.blocks, runId }),
    );
    cases["read.blocks.page"] = await sequential(options.iterations, () =>
      client.query(blocksPage, {
        documentId,
        paginationOpts: {
          cursor: null,
          maximumBytesRead: options.pageBytes,
          maximumRowsRead: options.pageBlocks,
          numItems: options.pageBlocks,
        },
        runId,
      }),
    );
    for (const limit of new Set([Math.min(64, options.updateRows), options.updateRows])) {
      cases[`read.updates.${limit}`] = await sequential(options.iterations, () =>
        client.query(updatesRead, { blockId: blocks[0]!.blockId, limit, runId }),
      );
    }

    cases["contention.monolith"] = await concurrent(
      contentionRounds,
      options.writers,
      (round, writer) =>
        writerClients[writer]!.mutation(documentUpdate, {
          id: documentRow,
          projection: projections[writer + 1]!,
          revision: 10_000 + round * options.writers + writer,
        }),
    );
    cases["contention.block.same"] = await concurrent(
      contentionRounds,
      options.writers,
      (round, writer) =>
        writerClients[writer]!.mutation(blockUpdate, {
          id: blockRows[0]!,
          projection: makeBlock(0, 10_000 + round * options.writers + writer).projection,
          revision: 10_000 + round * options.writers + writer,
        }),
    );
    cases["contention.block.different"] = await concurrent(
      contentionRounds,
      options.writers,
      (round, writer) => {
        const blockIndex = writer % blockRows.length;
        return writerClients[writer]!.mutation(blockUpdate, {
          id: blockRows[blockIndex]!,
          projection: makeBlock(blockIndex, 20_000 + round).projection,
          revision: 20_000 + round,
        });
      },
    );
    let nextUpdate = options.updateRows + options.iterations;
    cases["contention.update.same"] = await concurrent(
      contentionRounds,
      options.writers,
      (round, writer) => {
        const index = nextUpdate++;
        return writerClients[writer]!.mutation(updateCreate, {
          blockId: blocks[0]!.blockId,
          bytes: loroUpdates[index]!,
          documentId,
          runId,
          updateId: `${updateId(index)}-${round}-${writer}`,
        });
      },
    );
    if (options.limitBlocks > 0) limitProbe = await probeLimit(options.limitBlocks);
  } finally {
    for (let pass = 0; pass < 100; pass += 1) {
      const result = await client.mutation(remove, { limit: 512, runId });
      removed += result.removed;
      if (result.done) {
        cleanupComplete = true;
        break;
      }
    }
  }

  return {
    cases,
    configuration: { ...options, contentionRounds },
    deployment,
    generatedAt: new Date().toISOString(),
    model: {
      blockProjectionBytes: distribution(
        blocks.map((entry) => Buffer.byteLength(entry.projection)),
      ),
      documentProjectionBytes: Buffer.byteLength(projections[0]!),
      loroUpdateBytes: distribution(loroUpdates.map((bytes) => bytes.byteLength)),
    },
    limitProbe,
    runId,
    setupAndRunMs: performance.now() - setupStarted,
    slo: serviceLevel(cases),
    cleanup: { complete: cleanupComplete, removed },
  };
}

async function probeLimit(blockCount: number) {
  const blocks = Array.from({ length: blockCount }, (_, index) => makeBlock(index, 0));
  const projection = JSON.stringify({
    content: blocks.map((entry) => JSON.parse(entry.projection)),
    revision: 0,
    type: "doc",
  });
  const monolith = await attempt(async () => {
    await client.mutation(documentCreate, {
      documentId: "limit-document",
      projection,
      revision: 0,
      runId,
    });
  });
  const blockRows = await attempt(async () => {
    for (let offset = 0; offset < blocks.length; offset += 128) {
      await client.mutation(blocksCreate, {
        blocks: blocks.slice(offset, offset + 128),
        documentId: "limit-blocks",
        runId,
      });
    }
  });
  return { blockRows, documentBytes: Buffer.byteLength(projection), monolith };
}

async function attempt(operation: () => Promise<void>) {
  const started = performance.now();
  try {
    await operation();
    return { error: null, latencyMs: performance.now() - started, succeeded: true };
  } catch (error) {
    return { error: message(error), latencyMs: performance.now() - started, succeeded: false };
  }
}

async function sequential(
  count: number,
  operation: (index: number) => Promise<Measured>,
): Promise<CaseResult> {
  const samples: number[] = [];
  const transaction: Metrics[] = [];
  const errors: string[] = [];
  for (let index = 0; index < count; index += 1) {
    const started = performance.now();
    try {
      const result = await operation(index);
      samples.push(performance.now() - started);
      transaction.push(result.metrics);
    } catch (error) {
      errors.push(message(error));
    }
  }
  return caseResult(count, samples, transaction, errors);
}

async function concurrent(
  rounds: number,
  width: number,
  operation: (round: number, writer: number) => Promise<Measured>,
): Promise<CaseResult> {
  const samples: number[] = [];
  const transaction: Metrics[] = [];
  const errors: string[] = [];
  for (let round = 0; round < rounds; round += 1) {
    await Promise.all(
      Array.from({ length: width }, async (_, writer) => {
        const started = performance.now();
        try {
          const result = await operation(round, writer);
          samples.push(performance.now() - started);
          transaction.push(result.metrics);
        } catch (error) {
          errors.push(message(error));
        }
      }),
    );
  }
  return caseResult(rounds * width, samples, transaction, errors);
}

function caseResult(
  operations: number,
  samples: number[],
  transaction: Metrics[],
  errors: string[],
): CaseResult {
  return {
    errors: [...new Set(errors)].slice(0, 3),
    failures: operations - samples.length,
    latencyMs: distribution(samples),
    operations,
    samplesOverHardLimit: samples.filter((sample) => sample > options.hardLimitMs).length,
    samplesOverTarget: samples.filter((sample) => sample > options.targetMs).length,
    transaction: transactionSummary(transaction),
  };
}

function serviceLevel(cases: Record<string, CaseResult>): ServiceLevel {
  const candidateCases = [
    "write.block.sequential",
    "write.update.sequential",
    "read.blocks.page",
    "read.updates.64",
    `read.updates.${options.updateRows}`,
    "contention.block.same",
    "contention.block.different",
    "contention.update.same",
  ].filter((name, index, values) => cases[name] !== undefined && values.indexOf(name) === index);
  const violations = candidateCases.flatMap((name) => {
    const result = cases[name]!;
    const details = [];
    if (result.failures > 0) details.push(`${result.failures} failed`);
    if (result.samplesOverTarget > 0) {
      details.push(
        `${result.samplesOverTarget}/${result.operations} exceeded ${options.targetMs}ms`,
      );
    }
    if (result.samplesOverHardLimit > 0) {
      details.push(
        `${result.samplesOverHardLimit}/${result.operations} exceeded ${options.hardLimitMs}ms`,
      );
    }
    return details.length === 0 ? [] : [`${name}: ${details.join(", ")}`];
  });
  return {
    candidateCases,
    hardLimitMs: options.hardLimitMs,
    passed: violations.length === 0,
    targetMs: options.targetMs,
    violations,
  };
}

function transactionSummary(values: Metrics[]): Record<string, { maximum: number; mean: number }> {
  const keys = [
    "bytesRead",
    "bytesWritten",
    "databaseQueries",
    "documentsRead",
    "documentsWritten",
  ] as const;
  return Object.fromEntries(
    keys.map((key) => {
      const used = values.map((entry) => entry[key].used);
      return [key, { maximum: Math.max(0, ...used), mean: mean(used) }];
    }),
  );
}

function distribution(values: number[]): Distribution {
  if (values.length === 0) {
    return { maximum: 0, mean: 0, minimum: 0, p50: 0, p95: 0, p99: 0 };
  }
  const sorted = [...values].sort((left, right) => left - right);
  return {
    maximum: sorted.at(-1)!,
    mean: mean(sorted),
    minimum: sorted[0]!,
    p50: percentile(sorted, 0.5),
    p95: percentile(sorted, 0.95),
    p99: percentile(sorted, 0.99),
  };
}

function percentile(sorted: number[], value: number): number {
  return sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * value) - 1)]!;
}

function mean(values: number[]): number {
  return values.length === 0
    ? 0
    : values.reduce((total, value) => total + value, 0) / values.length;
}

function makeBlock(index: number, revision: number): Block {
  const overhead = 128;
  return {
    blockId: `block-${String(index).padStart(5, "0")}`,
    order: index,
    projection: JSON.stringify({
      attrs: { id: `block-${index}`, revision },
      content: [{ text: payload(Math.max(1, options.blockBytes - overhead), index), type: "text" }],
      type: "paragraph",
    }),
    revision,
  };
}

function payload(size: number, seed: number): string {
  let state = seed + 1;
  let value = "";
  while (value.length < size) {
    state = (state * 48_271) % 2_147_483_647;
    value += state.toString(36).padStart(7, "0");
  }
  return value.slice(0, size);
}

function makeLoroUpdates(count: number): ArrayBuffer[] {
  const doc = new LoroDoc();
  const text = doc.getText("body");
  const updates: ArrayBuffer[] = [];
  for (let index = 0; index < count; index += 1) {
    const from = doc.version();
    text.insert(index, String.fromCharCode(97 + (index % 26)));
    doc.commit();
    updates.push(buffer(doc.export({ from, mode: "update" })));
  }
  return updates;
}

function buffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

function updateId(index: number): string {
  return String(index).padStart(8, "0");
}

function integerArg(flag: string, fallback: number, minimum: number, maximum: number): number {
  const raw = benchValue(args, flag);
  const value = raw === undefined ? fallback : Number(raw);
  if (!Number.isInteger(value) || value < minimum || value > maximum) {
    throw new Error(`${flag} must be an integer between ${minimum} and ${maximum}`);
  }
  return value;
}

function requiredUrl(): string {
  const value = process.env.VITE_CONVEX_URL;
  if (!value) throw new Error("VITE_CONVEX_URL is required");
  const url = new URL(value);
  if (url.protocol !== "https:") throw new Error("VITE_CONVEX_URL must use HTTPS");
  return url.origin;
}

function verifyDeployment(name: string): void {
  const hostname = new URL(remoteUrl).hostname;
  if (!hostname.startsWith(`${name}.`)) {
    throw new Error(`deployment ${name} does not match ${remoteUrl}`);
  }
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function print(cases: Record<string, CaseResult>, slo: ServiceLevel, output: string): void {
  console.table(
    Object.entries(cases).map(([name, result]) => ({
      case: name,
      failures: result.failures,
      max: result.latencyMs.maximum.toFixed(1),
      overTarget: result.samplesOverTarget,
      p50: result.latencyMs.p50.toFixed(1),
      p95: result.latencyMs.p95.toFixed(1),
      read: result.transaction.bytesRead?.mean.toFixed(0),
      written: result.transaction.bytesWritten?.mean.toFixed(0),
    })),
  );
  console.log(
    slo.passed ? "Latency SLO passed." : `Latency SLO failed:\n${slo.violations.join("\n")}`,
  );
  console.log(`Wrote ${output}`);
}
