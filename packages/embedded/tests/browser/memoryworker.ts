import { makeFunctionReference } from "convex/server";

import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
import { testkitWasm } from "./harness/testkit";
/** Dedicated worker for release-WASM linear-memory measurements. */
import { WasmArtifact, type WasmSource } from "../../src/browser/artifact";
import { WasmInstance } from "../../src/browser/instance";
import { Opfs } from "../../src/browser/opfs";
import { Worker } from "../../src/browser/runtime";
import { WasmStore } from "../../src/browser/store";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { record } from "../../src/lib/record";
import { Reader } from "../../src/storage/reader";
import { Store } from "../../src/storage/store";
import type { StoreSchema } from "../../src/storage/types";
import { localIdForIndex } from "../testkit/id";
import { identityRowPartitions } from "../testkit/stress";
import { drain } from "../testkit/drain";

interface SeedRequest {
  op: "seed";
  rows: number;
  storageId: string;
}

interface MemoryRequest {
  op: "memory";
  rows: number;
  scenario: "boot" | "steady100" | "pull10k";
  storageId: string;
}

interface CandidateRequest {
  op: "candidate";
  rows: number;
  storageId: string;
}

interface CyclesRequest {
  op: "cycles";
  cycles: number;
  groups: number;
  storageId: string;
}

interface WatchRequest {
  op: "watch";
  cycles: number;
  rows: number;
  storageId: string;
}

export interface CycleSample {
  linearBytes: number;
  /** Live heap bytes after a full collection. */
  liveBytes: number;
  /** Live heap bytes as `close` resolved, before any collection. */
  closedBytes: number;
  /** The most heap bytes ever live at once, through this cycle. */
  peakBytes: number;
}

export interface WatchSample {
  baselineBytes: number;
  liveBytes: number;
  peakBytes: number;
  /** Linear memory after the first half of the cycles, and after all of them. */
  settledLinearBytes: number;
  linearBytes: number;
}

type Request = CandidateRequest | CyclesRequest | MemoryRequest | SeedRequest | WatchRequest;

const listDocuments = makeFunctionReference<"query", { limit?: number }>("documents:read");

self.onmessage = (event: MessageEvent<Request>) => {
  replyToWorkerRequest(handle(event.data));
};

function handle(request: Request): Promise<unknown> {
  switch (request.op) {
    case "seed":
      return seed(request);
    case "candidate":
      return measureCandidate(request);
    case "cycles":
      return cycles(request);
    case "watch":
      return watch(request);
    case "memory":
      return measure(request);
  }
}

/** The counting allocator's `heap_read`, which only the `--testkit` artifact exports. */
class Heap {
  private constructor(
    private readonly instance: WasmInstance,
    private readonly reader: () => unknown,
  ) {}

  /** The heap of an opened artifact, or the refusal of one built without `--testkit`. */
  static decode(artifact: unknown): Heap {
    const instance = record(artifact)?.instance;
    if (!(instance instanceof WasmInstance)) throw new Error("not an opened WASM artifact");
    const reader = instance.raw.exports.heap_read;
    if (typeof reader !== "function") {
      throw new Error("the WASM artifact exports no heap_read: build it with `--testkit`");
    }
    return new Heap(instance, () => Reflect.apply(reader, undefined, []));
  }

  read(): { live: number; peak: number } {
    const block = this.reader();
    const reply = typeof block === "number" ? this.instance.take(block) : undefined;
    if (reply === undefined) throw new Error("heap_read answered no reply");
    return Reader.reply(reply, (input) => {
      input.i64();
      input.i64();
      const live = input.i64();
      return { live, peak: input.i64() };
    });
  }
}

/**
 * A full JS collection, so whatever a closed store or stopped watch left unreachable is finalized
 * before the heap is read. The browser lane exposes `gc`.
 */
async function collect(): Promise<void> {
  const gc: unknown = Reflect.get(globalThis, "gc");
  if (typeof gc !== "function") throw new Error("the memory gates need --js-flags=--expose-gc");
  for (let pass = 0; pass < 2; pass += 1) {
    Reflect.apply(gc, globalThis, []);
    await new Promise<void>((resolve) => setTimeout(resolve, 0));
  }
}

/**
 * One artifact over one OPFS root opens the same store `cycles` times, writes `groups` commits,
 * and closes it. Linear memory never shrinks, so whatever a cycle leaves behind in the instance
 * every later cycle adds to; each sample is taken with the store closed.
 */
async function cycles(request: CyclesRequest): Promise<CycleSample[]> {
  const capture = installMemoryCapture();
  const opfs = new Opfs();
  let artifact: WasmArtifact | undefined;
  try {
    const { storeSchema } = await loadWorkerFixture();
    artifact = await WasmArtifact.open(testkitWasm(), { opfs });
    const { memory } = capture.read();
    const heap = Heap.decode(artifact);
    const path = `convex-embedded-${request.storageId}.db`;
    const samples: CycleSample[] = [];
    let index = 0;
    const { files } = await WasmArtifact.metadata(testkitWasm());
    for (let cycle = 0; cycle < request.cycles; cycle += 1) {
      await opfs.database(path, files);
      const store = new Store(
        await WasmStore.open(
          artifact.module.Store,
          path,
          path,
          EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        ),
      );
      try {
        await store.setup(storeSchema);
        for (let group = 0; group < request.groups; group += 1) {
          await store.commit(
            { deletes: [], docWrites: [remoteWrite(index)] },
            { changes: "include", source: "remote" },
          );
          index += 1;
        }
        await drain(store);
      } finally {
        await store.close();
      }
      const closedBytes = heap.read().live;
      await collect();
      const { live, peak } = heap.read();
      samples.push({
        linearBytes: memory.buffer.byteLength,
        liveBytes: live,
        closedBytes,
        peakBytes: peak,
      });
    }
    return samples;
  } finally {
    capture.restore();
    artifact?.pthreads.close();
    opfs.close();
  }
}

/** A watched query subscribed until its first result, then stopped, `cycles` times over. */
async function watch(request: WatchRequest): Promise<WatchSample> {
  const capture = installMemoryCapture();
  const { modules, storeSchema } = await loadWorkerFixture();
  const state = await openWithSchema(request.storageId, storeSchema, modules, testkitWasm());
  try {
    const heap = Heap.decode(state.wasm);
    await writeRows(state, request.rows);
    const once = async (): Promise<void> => {
      let stop: (() => void) | undefined;
      await new Promise<void>((resolve, reject) => {
        stop = state.runner.watch(listDocuments, { limit: 20 }, () => resolve(), reject);
      });
      stop?.();
      for (let turn = 0; turn < 2; turn += 1) {
        await new Promise<void>((resolve) => setTimeout(resolve, 0));
      }
    };
    const { memory } = capture.read();
    for (let warm = 0; warm < 8; warm += 1) await once();
    await collect();
    const baseline = heap.read();
    const half = Math.floor(request.cycles / 2);
    for (let cycle = 0; cycle < half; cycle += 1) await once();
    await collect();
    const settledLinearBytes = memory.buffer.byteLength;
    for (let cycle = half; cycle < request.cycles; cycle += 1) await once();
    await collect();
    const after = heap.read();
    return {
      baselineBytes: baseline.live,
      liveBytes: after.live,
      peakBytes: after.peak,
      settledLinearBytes,
      linearBytes: memory.buffer.byteLength,
    };
  } finally {
    capture.restore();
    await close(state);
  }
}

async function measureCandidate(request: CandidateRequest): Promise<{
  coldMs: number;
  initialKiB: number;
  maximumKiB: number;
  peakKiB: number;
  rows: number;
  rowsPerSecond: number;
  settledKiB: number;
  warmMs: number;
}> {
  const capture = installMemoryCapture();
  try {
    const { modules, storeSchema, wasm } = await loadWorkerFixture();
    const seeded = await openWithSchema(request.storageId, storeSchema, modules, wasm);
    const captured = capture.read();
    const initialKiB = memoryKiB(captured.memory);
    let peakKiB = initialKiB;
    const sample = () => {
      peakKiB = Math.max(peakKiB, memoryKiB(captured.memory));
    };
    try {
      await writeCandidateRows(seeded, request.rows, sample);
    } finally {
      await close(seeded);
    }
    sample();

    const target = candidateTargetSchema(storeSchema);
    const coldStarted = performance.now();
    const cold = await openWithSchema(request.storageId, target, modules, wasm);
    const coldMs = performance.now() - coldStarted;
    sample();
    const coldRows = await candidateRows(cold, request.rows);
    await close(cold);
    if (coldRows !== request.rows) {
      throw new Error(`cold candidate retained ${coldRows}/${request.rows} rows`);
    }

    const warmStarted = performance.now();
    const warm = await openWithSchema(request.storageId, target, modules, wasm);
    const warmMs = performance.now() - warmStarted;
    sample();
    const warmRows = await candidateRows(warm, request.rows);
    await close(warm);
    if (warmRows !== request.rows) {
      throw new Error(`warm candidate retained ${warmRows}/${request.rows} rows`);
    }
    const settledKiB = memoryKiB(captured.memory);
    return {
      coldMs,
      initialKiB,
      maximumKiB: captured.maximumPages * 64,
      peakKiB: Math.max(peakKiB, settledKiB),
      rows: request.rows,
      rowsPerSecond: Math.round(request.rows / (coldMs / 1_000)),
      settledKiB,
      warmMs,
    };
  } finally {
    capture.restore();
  }
}

async function writeCandidateRows(state: Worker, rows: number, sample: () => void): Promise<void> {
  for (const { identity, from, to } of identityRowPartitions(rows)) {
    await state.store.identity?.write(identity);
    for (let start = from; start < to; start += 1_000) {
      const end = Math.min(to, start + 1_000);
      await state.store.commit(
        {
          deletes: [],
          docWrites: Array.from({ length: end - start }, (_, offset) => {
            const index = start + offset;
            return {
              cols: [],
              creationTime: index + 1,
              data: { documentId: localIdForIndex("documents", index) },
              id: localIdForIndex("pins", index),
              table: "pins",
            };
          }),
        },
        { changes: "omit", source: "device" },
      );
      sample();
    }
  }
}

function candidateTargetSchema(storeSchema: StoreSchema): StoreSchema {
  return {
    ...storeSchema,
    hash: "b".repeat(64),
    tables: storeSchema.tables.map((table) => {
      if (table.name !== "pins") return table;
      if (table.document?.type !== "object") {
        throw new Error("candidate stress fixture requires an object pins schema");
      }
      return {
        ...table,
        columns: table.columns.some((column) => column.name === "version")
          ? table.columns
          : [...table.columns, { name: "version" }],
        document: {
          ...table.document,
          value: {
            ...table.document.value,
            version: { fieldType: { type: "number" }, optional: true },
          },
        },
      };
    }),
  };
}

async function candidateRows(state: Worker, rows: number): Promise<number> {
  let total = 0;
  for (const { identity, from, to } of identityRowPartitions(rows)) {
    await state.store.identity?.write(identity);
    const count = (await state.store.doc.count.read({ table: "pins" })) ?? 0;
    const expected = to - from;
    if (count !== expected) {
      throw new Error(`${identity} candidate partition retained ${count}/${expected} pin rows`);
    }
    total += count;
  }
  return total;
}

async function seed(request: SeedRequest): Promise<{ rows: number }> {
  const state = await open(request.storageId);
  try {
    await writeRows(state, request.rows);
    await drain(state.store);
    return { rows: (await state.store.doc.count.read({ table: "documents" })) ?? 0 };
  } finally {
    await close(state);
  }
}

async function measure(request: MemoryRequest): Promise<{
  initialKiB: number;
  jsHeapUsedKiB: number | null;
  maximumKiB: number;
  peakKiB: number;
  rows: number;
  scenario: MemoryRequest["scenario"];
  settledKiB: number;
}> {
  const capture = installMemoryCapture();
  let state: Worker | undefined;
  try {
    const jsHeapBeforeKiB = readJsHeapKiB();
    state = await open(request.storageId);
    const captured = capture.read();
    const initialKiB = memoryKiB(captured.memory);
    let peakKiB = initialKiB;
    const sample = () => {
      peakKiB = Math.max(peakKiB, memoryKiB(captured.memory));
    };

    await writeRows(state, request.rows, sample);
    await drain(state.store);
    sample();
    const settledKiB = memoryKiB(captured.memory);
    const jsHeapAfterKiB = readJsHeapKiB();
    return {
      initialKiB,
      jsHeapUsedKiB:
        jsHeapAfterKiB === null || jsHeapBeforeKiB === null
          ? null
          : Math.max(jsHeapBeforeKiB, jsHeapAfterKiB),
      maximumKiB: captured.maximumPages * 64,
      peakKiB: Math.max(peakKiB, settledKiB),
      rows: (await state.store.doc.count.read({ table: "documents" })) ?? 0,
      scenario: request.scenario,
      settledKiB,
    };
  } finally {
    capture.restore();
    if (state !== undefined) await close(state);
  }
}

async function open(storageId: string): Promise<Worker> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  return await openWithSchema(storageId, storeSchema, modules, wasm);
}

async function openWithSchema(
  storageId: string,
  storeSchema: StoreSchema,
  modules: Awaited<typeof import("virtual:convex-embedded")>["modules"],
  wasm: WasmSource,
): Promise<Worker> {
  return await Worker.open({
    modules,
    storagePath: `convex-embedded-${storageId}.db`,
    storeSchema,
    wasm,
  });
}

async function close(state: Worker): Promise<void> {
  await drain(state.store);
  await state.store.close();
  state.opfs.close();
}

async function writeRows(
  state: Worker,
  rows: number,
  sample: () => void = () => undefined,
): Promise<void> {
  const batchSize = 1_000;
  for (let start = 0; start < rows; start += batchSize) {
    const end = Math.min(rows, start + batchSize);
    await state.store.commit(
      {
        deletes: [],
        docWrites: Array.from({ length: end - start }, (_, offset) => remoteWrite(start + offset)),
      },
      { changes: "include", source: "remote" },
    );
    sample();
  }
}

function remoteWrite(index: number): {
  cols: { idx_slug: string; idx_updated_at: number };
  creationTime: number;
  data: { body: string; slug: string; title: string; updatedAt: number };
  id: string;
  table: "documents";
} {
  const key = index.toString(36);
  return {
    cols: { idx_slug: `memory-${key}`, idx_updated_at: -index - 1 },
    creationTime: index + 1,
    data: {
      body: JSON.stringify([
        { content: `memory-${index}`, props: { level: 1 }, type: "heading" },
        { content: `${"x".repeat(512)}-${index}`, type: "paragraph" },
      ]),
      slug: `memory-${key}`,
      title: `memory-row-${index}`,
      updatedAt: -index - 1,
    },
    id: localIdForIndex("documents", index),
    table: "documents",
  };
}

function installMemoryCapture(): {
  read(): { maximumPages: number; memory: WebAssembly.Memory };
  restore(): void;
} {
  const original = WebAssembly.Memory;
  let maximumPages = 0;
  let memory: WebAssembly.Memory | undefined;
  const replacement = new Proxy(original, {
    construct(target, args) {
      const descriptor = args[0] as WebAssembly.MemoryDescriptor;
      const instance = Reflect.construct(target, args, target) as WebAssembly.Memory;
      maximumPages = descriptor.maximum ?? descriptor.initial;
      memory = instance;
      return instance;
    },
  });
  Object.defineProperty(WebAssembly, "Memory", {
    configurable: true,
    value: replacement,
    writable: true,
  });
  return {
    read: () => {
      if (memory === undefined || maximumPages === 0) {
        throw new Error("packaged runtime did not construct an observable WebAssembly.Memory");
      }
      return { maximumPages, memory };
    },
    restore: () => {
      Object.defineProperty(WebAssembly, "Memory", {
        configurable: true,
        value: original,
        writable: true,
      });
    },
  };
}

function memoryKiB(memory: WebAssembly.Memory): number {
  return memory.buffer.byteLength / 1024;
}

function readJsHeapKiB(): number | null {
  const memory = (performance as Performance & { memory?: { usedJSHeapSize?: number } }).memory;
  return memory?.usedJSHeapSize === undefined ? null : memory.usedJSHeapSize / 1024;
}
