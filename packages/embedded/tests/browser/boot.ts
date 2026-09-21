import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the headless boot stress harness. It runs inside a Worker so OPFS sync
 * access handles are available, and exposes three command shapes over `postMessage`:
 *
 * - `seed`: opens the store, writes many rows across tables and commits many mutations so the
 *   OPFS database and write-ahead log grow multi-megabyte, checkpoints, and closes cleanly.
 * - `boot`: opens the store, records the `worker:store:*` boot phase timings surfaced through the
 *   runtime debug bridge, reads a row count to prove the seeded data survived, and closes cleanly.
 * - `wound`: opens the store and writes a few rows but deliberately does NOT close — the harness
 *   `Worker.terminate()`s this worker mid-flight to leave the OPFS sync access handle held by a
 *   dead predecessor, reproducing the reclaim-contention boot hang.
 *
 * No live backend is involved; the worker drives the packaged WASM store directly.
 */
import { makeFunctionReference } from "convex/server";

import type { Span } from "../../src/runtime/trace";
import { Opfs } from "../../src/browser/opfs";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { WasmArtifact } from "../../src/browser/artifact";
import { WasmStore } from "../../src/browser/store";
import { Store } from "../../src/storage/store";
import { Worker } from "../../src/browser/runtime";
import type { StoreSchema } from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";

const createDocument = makeFunctionReference<
  "mutation",
  { slug: string; title: string; updatedAt: number },
  { _id: string }
>("documents:write");

interface SeedRequest {
  op: "seed";
  storageId: string;
  rows: number;
}

interface BootRequest {
  op: "boot";
  storageId: string;
  storageWaitNoticeMs?: number;
}

interface WoundRequest {
  op: "wound";
  storageId: string;
  rows: number;
}

interface WoundStageRequest {
  op: "woundStage";
  stage: "open" | "commit" | "wal" | "close";
  storageId: string;
}

interface HoldRequest {
  op: "hold";
  storageId: string;
}

interface TemporaryRequest {
  op: "temporary";
  rows: number;
  storageId: string;
}

interface TemporaryResult {
  degradations: Array<Record<string, unknown> | undefined>;
  persistence: string | undefined;
  rows: number;
}

interface QuotaRequest {
  op: "quota";
  rows: number;
  storageId: string;
}

interface QuotaResult {
  refusedWrites: number;
  rowsAfter: number;
  walError: string | undefined;
}

interface ReleaseRequest {
  op: "release";
}

interface DamageRequest {
  op: "damage";
  storageId: string;
}

interface InspectRequest {
  op: "inspect";
  storageId: string;
}

interface OrderRequest {
  op: "order";
  storageId: string;
}

type BootPhaseTimings = Record<string, number>;

interface BootResult {
  phases: BootPhaseTimings;
  rows: number;
  openSetupMs: number;
  acquired: BootPhaseTimings;
  /** The closed `runtime.open` span, with the boot milestones as its events. */
  open: Span | undefined;
}

interface SeedResult {
  rows: number;
  dbBytes: number;
  walBytes: number;
}

let heldOpfs: Opfs | undefined;

self.onmessage = (
  event: MessageEvent<
    | SeedRequest
    | BootRequest
    | WoundRequest
    | WoundStageRequest
    | HoldRequest
    | ReleaseRequest
    | DamageRequest
    | OrderRequest
    | InspectRequest
    | TemporaryRequest
    | QuotaRequest
  >,
) => {
  const request = event.data;
  if (request.op === "release") {
    heldOpfs?.close();
    heldOpfs = undefined;
    self.postMessage({ ok: true, result: { released: true } });
    return;
  }
  const handler =
    request.op === "seed"
      ? seed(request)
      : request.op === "order"
        ? order(request)
        : request.op === "damage"
          ? damage(request)
          : request.op === "inspect"
            ? inspect(request)
            : request.op === "boot"
              ? boot(request)
              : request.op === "hold"
                ? hold(request)
                : request.op === "temporary"
                  ? temporary(request)
                  : request.op === "quota"
                    ? quota(request)
                    : request.op === "woundStage"
                      ? woundStage(request)
                      : wound(request);
  replyToWorkerRequest(handler);
};

/**
 * Exercises the packaged WASM store directly, without the local-function runtime. This is the
 * browser counterpart to the storage engine's order-key tests: all query shapes must honor the
 * requested direction before higher layers can rely on them.
 */
async function order(request: OrderRequest): Promise<Record<string, string[]>> {
  const { wasm } = await loadWorkerFixture();
  const opfs = new Opfs();
  const path = storagePath(request.storageId);
  await opfs.database(path);
  const artifact = await WasmArtifact.open(wasm, { opfs });
  const store = new Store(
    await WasmStore.open(artifact.module.Store, path, path, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY),
  );
  const schema: StoreSchema = {
    hash: "f".repeat(64),
    tables: [
      {
        name: "rows",
        placement: "replicated",
        columns: [{ name: "bucket" }, { name: "rank" }],
        indexes: [
          { name: "by_bucket", fields: ["bucket"] },
          { name: "by_bucket_rank", fields: ["bucket", "rank"] },
        ],
      },
    ],
  };
  try {
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        {
          cols: { bucket: "same", rank: 2 },
          creationTime: 30,
          data: { bucket: "same", rank: 2 },
          id: "a",
          table: "rows",
        },
        {
          cols: { bucket: "same", rank: 3 },
          creationTime: 10,
          data: { bucket: "same", rank: 3 },
          id: "b",
          table: "rows",
        },
        {
          cols: { bucket: "same", rank: 1 },
          creationTime: 20,
          data: { bucket: "same", rank: 1 },
          id: "c",
          table: "rows",
        },
      ],
    });
    const ids = async (index: string | undefined, order: "asc" | "desc") =>
      (await store.doc.page.read({ table: "rows", index, order })).docs.map(
        (document) => document._id,
      );
    return {
      tableAsc: await ids(undefined, "asc"),
      tableDesc: await ids(undefined, "desc"),
      singleAsc: await ids("by_bucket", "asc"),
      singleDesc: await ids("by_bucket", "desc"),
      multiAsc: await ids("by_bucket_rank", "asc"),
      multiDesc: await ids("by_bucket_rank", "desc"),
    };
  } finally {
    await store.close().catch(() => undefined);
    artifact.pthreads.close();
    opfs.close();
  }
}

const damageBytes = new TextEncoder().encode("embedded-corrupt-database");

async function damage(request: DamageRequest): Promise<{ bytes: number[] }> {
  return await withRegisteredDatabase(request.storageId, "damaged", async (file) => {
    file.truncate(0);
    file.write(damageBytes, { at: 0 });
    file.flush();
    return { bytes: [...damageBytes] };
  });
}

async function inspect(request: InspectRequest): Promise<{ bytes: number[] }> {
  return await withRegisteredDatabase(request.storageId, "inspected", async (file) => {
    const bytes = new Uint8Array(damageBytes.length);
    file.read(bytes, { at: 0 });
    return { bytes: [...bytes] };
  });
}

async function withRegisteredDatabase<Result>(
  storageId: string,
  operation: string,
  run: (file: NonNullable<ReturnType<Opfs["file"]>>) => Promise<Result>,
): Promise<Result> {
  const path = storagePath(storageId);
  return await withOpfs(async (opfs) => {
    await opfs.database(path);
    const file = opfs.file(path);
    if (file === undefined) throw new Error(`${operation} database handle was not registered`);
    return await run(file);
  });
}

async function withOpfs<Result>(run: (opfs: Opfs) => Promise<Result>): Promise<Result> {
  const opfs = new Opfs();
  try {
    return await run(opfs);
  } finally {
    opfs.close();
  }
}

async function hold(request: HoldRequest): Promise<{ held: true }> {
  const path = storagePath(request.storageId);
  heldOpfs = new Opfs();
  await heldOpfs.database(path);
  return { held: true };
}

function storagePath(storageId: string): string {
  return `convex-embedded-${storageId}.db`;
}

/** Opens with OPFS denied to this worker: the temporary store stands in and says so. */
async function temporary(request: TemporaryRequest): Promise<TemporaryResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  Object.defineProperty(navigator, "storage", { configurable: true, value: undefined });
  let persistence: string | undefined;
  let open: Span | undefined;
  const state = await Worker.open({
    modules,
    page: {
      frame: (frame) => {
        if (frame.local?.status === "ready") persistence = frame.local.persistence;
      },
      observed: () => true,
      settled: () => undefined,
      span: (span) => {
        if (span.name === "runtime.open" && span.end !== undefined) open = span;
      },
    },
    storagePath: path,
    storeSchema,
    temporaryStoragePath: `:memory:${path}`,
    wasm,
  });
  try {
    for (let index = 0; index < request.rows; index += 1) await writeSeedRow(state, index);
    return {
      degradations: (open?.events ?? [])
        .filter((event) => event.name === "degraded")
        .map((event) => event.attributes),
      persistence,
      rows: (await state.store.doc.count.read({ table: "documents" })) ?? 0,
    };
  } finally {
    await state.close().catch(() => undefined);
  }
}

/**
 * Seeds rows, then refuses every OPFS write with a quota error across one WAL write: the write
 * must fail rather than wedge, and the store must take rows again once the quota clears.
 */
async function quota(request: QuotaRequest): Promise<QuotaResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const state = await Worker.open({ modules, storagePath: path, storeSchema, wasm });
  let refusedWrites = 0;
  let refusing = false;
  try {
    for (let index = 0; index < request.rows; index += 1) await writeSeedRow(state, index);
    for (const suffix of ["", "-wal", "-shm"]) {
      const sync = state.opfs.file(`${path}${suffix}`);
      if (sync === undefined) throw new Error(`no open handle for ${path}${suffix}`);
      const write = sync.write.bind(sync);
      sync.write = (buffer, options) => {
        if (!refusing) return write(buffer, options);
        refusedWrites += 1;
        throw new DOMException("The quota has been exceeded.", "QuotaExceededError");
      };
    }
    refusing = true;
    let walError: string | undefined;
    try {
      await state.store.wal.write();
    } catch (error) {
      walError = error instanceof Error ? error.message : String(error);
    }
    refusing = false;
    await writeSeedRow(state, request.rows);
    await state.store.wal.write();
    return {
      refusedWrites,
      rowsAfter: (await state.store.doc.count.read({ table: "documents" })) ?? 0,
      walError,
    };
  } finally {
    await state.close().catch(() => undefined);
  }
}

async function seed(request: SeedRequest): Promise<SeedResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const state = await Worker.open({
    modules,
    storagePath: path,
    storeSchema,
    wasm,
  });
  let rows = 0;
  let dbBytes = 0;
  let walBytes = 0;
  try {
    for (let index = 0; index < request.rows; index += 1) {
      await writeSeedRow(state, index);
    }
    rows = (await state.store.doc.count.read({ table: "documents" })) ?? 0;
    await state.store.wal.write();
    dbBytes = fileBytes(state.opfs, path);
    walBytes = fileBytes(state.opfs, `${path}-wal`);
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
  return { dbBytes, rows, walBytes };
}

async function boot(request: BootRequest): Promise<BootResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const phases: BootPhaseTimings = {};
  const acquired: BootPhaseTimings = {};
  let open: Span | undefined;
  const openSetupStartedAt = getTimerTime();
  const state = await Worker.open({
    modules,
    page: {
      frame: () => undefined,
      observed: () => true,
      settled: () => undefined,
      span: (span) => {
        if (span.name === "runtime.open" && span.end !== undefined) open = span;
      },
    },
    storageWaitNoticeMs: request.storageWaitNoticeMs,
    storagePath: path,
    storeSchema,
    wasm,
  });
  // Each milestone lasts until the next event on the open span; an acquisition notice is a
  // `degraded` event keyed by its attempt.
  const events = open?.events ?? [];
  for (const [index, event] of events.entries()) {
    const kind = event.attributes?.kind;
    if (event.name === "degraded") {
      if (kind === "opfs-acquire-retry" || kind === "opfs-acquire-reclaimed") {
        acquired[`${kind}:${Number(event.attributes?.attempt ?? 0)}`] = Number(
          event.attributes?.waited_ms ?? 0,
        );
      }
      continue;
    }
    const next = events.slice(index + 1).find((later) => later.name !== "degraded");
    if (next !== undefined) phases[event.name] = next.at - event.at;
  }
  let rows = 0;
  try {
    rows = (await state.store.doc.count.read({ table: "documents" })) ?? 0;
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
  return {
    acquired,
    openSetupMs: getTimerTime() - openSetupStartedAt,
    phases,
    rows,
    open,
  };
}

async function wound(request: WoundRequest): Promise<never> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const state = await Worker.open({
    modules,
    storagePath: path,
    storeSchema,
    wasm,
  });
  for (let index = 0; index < request.rows; index += 1) {
    await writeSeedRow(state, index);
  }
  self.postMessage({ ok: true, result: { wounded: true } });
  await new Promise<never>(() => undefined);
  throw new Error("unreachable");
}

async function woundStage(request: WoundStageRequest): Promise<never> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const announce = () => {
    self.postMessage({ ok: true, result: { stage: request.stage, wounding: true } });
  };
  // The `open` stage dies between the WASM load and the store open. The runtime reports each
  // open milestone as a `starting` frame; the third — after `opfs-register` and `wasm-load` — is
  // `store-open`, posted just before `WasmStore.open` runs.
  let milestones = 0;
  const state = await Worker.open({
    modules,
    page: {
      frame: (frame) => {
        if (frame.local?.status !== "starting") return;
        milestones += 1;
        if (request.stage === "open" && milestones === 3) announce();
      },
      observed: () => false,
      settled: () => undefined,
      span: () => undefined,
    },
    storagePath: path,
    storeSchema,
    wasm,
  });
  if (request.stage === "commit") {
    const commit = writeSeedRow(state, 900_000);
    announce();
    await commit;
  } else if (request.stage === "wal") {
    await writeSeedRow(state, 900_001);
    const walWrite = state.store.wal.write();
    announce();
    await walWrite;
  } else if (request.stage === "close") {
    const close = state.store.close();
    announce();
    await close;
  }
  await new Promise<never>(() => undefined);
  throw new Error("unreachable");
}

async function writeSeedRow(state: Worker, index: number): Promise<void> {
  await state.runner.mutation(createDocument, seedFields(index));
}

function seedFields(index: number): {
  slug: string;
  title: string;
  updatedAt: number;
} {
  // `title` is the table's only merge text field, so the filler that makes the seeded store
  // multi-megabyte has to ride there; `body` is a collaborative document and takes no string.
  const filler = "x".repeat(512);
  return {
    slug: `seed-${index}`,
    title: `seed-${index}-${filler}`,
    updatedAt: index,
  };
}

function fileBytes(opfs: Opfs, path: string): number {
  return opfs.file(path)?.getSize() ?? 0;
}
