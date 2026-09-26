import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
/**
 * Dedicated worker for the headless boot stress harness. It runs inside a Worker so OPFS sync
 * access handles are available, and exposes three command shapes over `postMessage`:
 *
 * - `seed`: opens the store, writes many rows across tables and commits many mutations so the
 *   OPFS database and write-ahead log grow multi-megabyte, checkpoints, and closes cleanly.
 * - `boot`: opens the store, keeps the closed `runtime.open` span with its boot milestones, reads a
 *   row count to prove the seeded data survived, and closes cleanly.
 * - `wound`: opens the store and writes a few rows but deliberately does NOT close — the harness
 *   `Worker.terminate()`s this worker mid-flight to leave the OPFS sync access handle held by a
 *   dead predecessor, reproducing the reclaim-contention boot hang.
 *
 * No live backend is involved; the worker drives the packaged WASM store directly.
 */
import { makeFunctionReference } from "convex/server";

import type { Span } from "../../src/runtime/trace";
import type { MutationRecord } from "../../src/storage/types";
import { Value } from "../../src/runtime/value";
import { Pool } from "./harness/pool";

import { WasmArtifact } from "../../src/browser/artifact";
import { Opfs } from "../../src/browser/opfs";
import { Worker } from "../../src/browser/runtime";

const createDocument = makeFunctionReference<
  "mutation",
  { slug: string; title: string; updatedAt: number },
  { _id: string }
>("documents:write");

const listDocuments = makeFunctionReference<"query", { limit: number }, unknown[]>(
  "documents:read",
);

interface SeedRequest {
  op: "seed";
  storageId: string;
  rows: number;
}

interface BootRequest {
  op: "boot";
  documents?: boolean;
  recover?: { mutationId: string; index: number };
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

interface WriteFaultRequest {
  op: "writeFault";
  fault: "short" | "overreported";
  rows: number;
  storageId: string;
}

export interface WriteFaultResult {
  accepted: string[];
  acknowledged: boolean;
  baseline: unknown[];
  error: { name: string; message: string; code?: unknown } | undefined;
  mutationId: string;
  writes: Array<{ offset: number; requested: number; stored: number; reported: number }>;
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

export interface BootResult {
  rows: number;
  documents?: unknown[];
  recovery?: {
    record: MutationRecord;
    terminal: MutationRecord;
    result: unknown;
    replay: unknown;
    documents: unknown[];
  };
  /** The closed `runtime.open` span, with the boot milestones as its events. */
  open: Span | undefined;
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
    | InspectRequest
    | TemporaryRequest
    | QuotaRequest
    | WriteFaultRequest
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
                  : request.op === "writeFault"
                    ? writeFault(request)
                    : request.op === "woundStage"
                      ? woundStage(request)
                      : wound(request);
  replyToWorkerRequest(handler);
};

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
    await opfs.database(path, await storeFiles());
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
  await heldOpfs.database(path, await storeFiles());
  return { held: true };
}

async function storeFiles(): Promise<readonly string[]> {
  const { wasm } = await loadWorkerFixture();
  return (await WasmArtifact.metadata(wasm)).files;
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
 * Seeds rows, then refuses every OPFS write with a quota error across one log fold: the fold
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
    for (const suffix of await storeFiles()) {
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

async function writeFault(request: WriteFaultRequest): Promise<WriteFaultResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const state = await Worker.open({ modules, storagePath: path, storeSchema, wasm });
  for (let index = 0; index < request.rows; index += 1) await writeSeedRow(state, index);
  await state.store.wal.write();
  const baseline = await readDocuments(state);
  const slots = (await storeFiles()).flatMap((suffix) => state.opfs.file(`${path}${suffix}`) ?? []);
  const log = Pool.current(slots)?.slot;
  if (log === undefined) throw new Error("fault target has no commit log");
  const write = log.write.bind(log);
  const writes: WriteFaultResult["writes"] = [];
  log.write = (buffer, options) => {
    if (writes.length !== 0) return write(buffer, options);
    const stored = write(
      request.fault === "short" ? buffer.subarray(0, Math.floor(buffer.length / 2)) : buffer,
      options,
    );
    const reported = request.fault === "short" ? stored : buffer.length + 1;
    writes.push({ offset: options.at, requested: buffer.length, stored, reported });
    return reported;
  };
  const mutationId = `${request.storageId}:fault`;
  const accepted: string[] = [];
  let acknowledged = false;
  let error: WriteFaultResult["error"];
  try {
    await state.runner.mutation(createDocument, seedFields(request.rows), {
      mutationId,
      mutationIsFresh: true,
      onAccepted: (id) => accepted.push(id),
    });
    acknowledged = true;
  } catch (failure) {
    error =
      failure instanceof Error
        ? {
            name: failure.name,
            message: failure.message,
            ...("code" in failure ? { code: failure.code } : {}),
          }
        : { name: "unknown", message: String(failure) };
  }
  // The caller terminates this worker so close cannot repair the failed log before recovery.
  return { accepted, acknowledged, baseline, error, mutationId, writes };
}

async function seed(request: SeedRequest): Promise<{ rows: number }> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  const state = await Worker.open({ modules, storagePath: path, storeSchema, wasm });
  try {
    for (let index = 0; index < request.rows; index += 1) {
      await writeSeedRow(state, index);
    }
    const rows = (await state.store.doc.count.read({ table: "documents" })) ?? 0;
    await state.store.wal.write();
    return { rows };
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
}

async function boot(request: BootRequest): Promise<BootResult> {
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const path = storagePath(request.storageId);
  let open: Span | undefined;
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
  let rows = 0;
  let documents: unknown[] | undefined;
  let recovery: BootResult["recovery"];
  try {
    rows = (await state.store.doc.count.read({ table: "documents" })) ?? 0;
    if (request.documents) documents = await readDocuments(state);
    if (request.recover) {
      const { mutationId, index } = request.recover;
      const args = seedFields(index);
      const call = { mutationId, name: "documents:write", args: Value.encode(args) };
      const record = await state.store.mutation.write(call);
      const result = await state.runner.mutation(createDocument, args, { mutationId });
      const replay = await state.runner.mutation(createDocument, args, { mutationId });
      recovery = {
        record,
        terminal: await state.store.mutation.write(call),
        result,
        replay,
        documents: await readDocuments(state),
      };
    }
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
  return {
    rows,
    open,
    ...(documents === undefined ? {} : { documents }),
    ...(recovery === undefined ? {} : { recovery }),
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
  // open milestone as a `starting` frame; the third — after `opfs-cell` and `wasm-load` — is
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

async function readDocuments(state: Worker): Promise<unknown[]> {
  const documents = await state.runner.query(listDocuments, { limit: 64 });
  if (!Array.isArray(documents)) throw new Error("document query did not return an array");
  return documents;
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
