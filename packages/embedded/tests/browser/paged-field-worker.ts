import { makeFunctionReference } from "convex/server";

import { Field, type MergeDocScope } from "../../src/runtime/field";
import type { ContainerRef } from "../../src/merge/binding";
import { Worker } from "../../src/browser/runtime";
import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
import { hostedId, localIdForIndex } from "../testkit/id";

interface Request {
  bytes: number;
  storageId: string;
}

interface Result {
  authorMs: number;
  groupMs: { first: number; last: number; max: number };
  bytes: number;
  groups: number;
  initialKiB: number;
  lastGroupMs: number;
  peakKiB: number;
  readMs: number;
  reopenMs: number;
  reopenedKiB: number;
}

interface Progress {
  phase: string;
  group: number;
  elapsedMs: number;
  peakKiB: number;
  lastGroupMs: number;
  beforeAuthorKiB: number;
  beforeApplyKiB: number;
  afterApplyKiB: number;
}

const documentBodyApply = makeFunctionReference<
  "mutation",
  { id: string; update: ArrayBuffer },
  null
>("documents:bodyApply");
const CHUNK_BYTES = 16 * 1024;
const MAX_PEAK_KIB = 256 * 1024;

self.onmessage = (event: MessageEvent<Request>) => {
  replyToWorkerRequest(measure(event.data));
};

async function measure(request: Request): Promise<Result> {
  const original = WebAssembly.Memory;
  let memory: WebAssembly.Memory | undefined;
  let memoryConstructions = 0;
  Object.defineProperty(WebAssembly, "Memory", {
    configurable: true,
    value: new Proxy(original, {
      construct(target, args) {
        const instance = Reflect.construct(target, args, target) as WebAssembly.Memory;
        memory = instance;
        memoryConstructions += 1;
        return instance;
      },
    }),
    writable: true,
  });
  const { modules, storeSchema, wasm } = await loadWorkerFixture();
  const { embeddedManifest, localModules } = await import("virtual:convex-embedded");
  const { embeddedIdentity } = await import("virtual:convex-embedded/identity");
  const moduleGraphHash = embeddedIdentity.moduleGraphHash;
  const storagePath = `convex-embedded-${request.storageId}.db`;
  let state: Worker | undefined;
  let field: Awaited<ReturnType<typeof openField>> | undefined;
  let phase = "open";
  try {
    state = await Worker.open({
      localModules,
      manifest: embeddedManifest,
      moduleGraphHash,
      modules,
      storagePath,
      storeSchema,
      wasm,
    });
    let opened = memory;
    if (opened === undefined) throw new Error("WASM memory was not constructed");
    const initialKiB = opened.buffer.byteLength / 1024;
    let peakKiB = initialKiB;
    const sample = () => {
      peakKiB = Math.max(peakKiB, opened!.buffer.byteLength / 1024);
    };
    let mutationId = 0;
    let beforeApplyKiB = 0;
    let afterApplyKiB = 0;
    const observeApply = (phase: "before" | "after") => {
      if (phase === "before") beforeApplyKiB = opened!.buffer.byteLength / 1024;
      else afterApplyKiB = opened!.buffer.byteLength / 1024;
    };
    const mutate = async (ref: typeof documentBodyApply, args: Record<string, unknown>) =>
      await state!.runner.mutation(ref, args, {
        mutationIsFresh: true,
        mutationId: `${request.storageId}:${++mutationId}`,
        pushCall: { fn: "documents:bodyApply", rngSeed: crypto.randomUUID() },
      });
    phase = "seed";
    const id = localIdForIndex("documents", 31337);
    await state.store.commit(
      {
        deletes: [],
        docWrites: [
          {
            table: "documents",
            id,
            data: { body: {}, slug: request.storageId, title: "paged field", updatedAt: 1 },
            cols: { idx_slug: request.storageId, idx_updated_at: 1 },
            creationTime: 1,
          },
        ],
        idMappings: [
          {
            table: "documents",
            localId: id,
            convexId: hostedId(),
            mapping: "mapped",
            createdTime: 1,
            updatedTime: 1,
          },
        ],
      },
      { changes: "omit", source: "remote" },
    );
    phase = "field open";
    field = await openField(state, id, mutate, observeApply);
    phase = "container create";
    const created = await field.author((group) => {
      const text = group.text();
      group.map.assign({ target: group.root, key: "body", value: text });
      return text;
    });
    const ref = { id: created.result, kind: "text" as const };
    const groups = Math.ceil(request.bytes / CHUNK_BYTES);
    let lastGroupMs = 0;
    const groupSamples: number[] = [];
    let beforeAuthorKiB = 0;
    const authorStarted = performance.now();
    const progress = (group: number) => {
      self.postMessage({
        progress: {
          phase,
          group,
          elapsedMs: performance.now() - authorStarted,
          peakKiB,
          lastGroupMs,
          beforeAuthorKiB,
          beforeApplyKiB,
          afterApplyKiB,
        } satisfies Progress,
      });
    };
    for (let index = 0; index < groups; index++) {
      phase = "author";
      const length = Math.min(CHUNK_BYTES, request.bytes - index * CHUNK_BYTES);
      beforeAuthorKiB = opened.buffer.byteLength / 1024;
      const started = performance.now();
      await field.author((group) => {
        group.text.insert({ target: ref.id, at: { type: "end" }, text: "x".repeat(length) });
        return null;
      });
      lastGroupMs = performance.now() - started;
      groupSamples.push(lastGroupMs);
      sample();
      progress(index + 1);
      if (peakKiB > MAX_PEAK_KIB) {
        throw new Error(`WASM memory exceeded ${MAX_PEAK_KIB} KiB at group ${index + 1}`);
      }
    }
    const authorMs = performance.now() - authorStarted;
    const readStarted = performance.now();
    phase = "read";
    progress(groups);
    if ((await readBytes(field, ref)) !== request.bytes) throw new Error("field length changed");
    const readMs = performance.now() - readStarted;
    await field.flush();
    phase = "first close";
    progress(groups);
    await field.close();
    field = undefined;
    await state.close();
    state = undefined;
    sample();
    opened = undefined;

    const reopenStarted = performance.now();
    phase = "reopen";
    progress(groups);
    state = await Worker.open({
      localModules,
      manifest: embeddedManifest,
      moduleGraphHash,
      modules,
      storagePath,
      storeSchema,
      wasm,
    });
    const reopenMs = performance.now() - reopenStarted;
    const reopened = memory;
    if (reopened === undefined || memoryConstructions !== 2)
      throw new Error("fresh reopen did not construct a new WASM memory");
    field = await openField(
      state,
      id,
      async (ref, args) =>
        await state!.runner.mutation(ref, args, {
          mutationIsFresh: true,
          mutationId: `${request.storageId}:${++mutationId}`,
          pushCall: { fn: "documents:bodyApply", rngSeed: crypto.randomUUID() },
        }),
      () => undefined,
    );
    if ((await readBytes(field, ref)) !== request.bytes)
      throw new Error("reopened field length changed");
    const reopenedKiB = reopened.buffer.byteLength / 1024;
    const mean = (values: number[]) =>
      values.reduce((sum, value) => sum + value, 0) / values.length;
    return {
      authorMs,
      groupMs: {
        first: mean(groupSamples.slice(0, 8)),
        last: mean(groupSamples.slice(-8)),
        max: Math.max(...groupSamples),
      },
      bytes: request.bytes,
      groups,
      initialKiB,
      lastGroupMs,
      peakKiB,
      readMs,
      reopenMs,
      reopenedKiB,
    };
  } catch (error) {
    throw new Error(`${phase}: ${error instanceof Error ? error.message : String(error)}`);
  } finally {
    await field?.close();
    await state?.close();
    Object.defineProperty(WebAssembly, "Memory", {
      configurable: true,
      value: original,
      writable: true,
    });
  }
}

async function openField(
  state: Worker,
  id: string,
  mutate: (
    ref: typeof documentBodyApply,
    args: { id: string; update: ArrayBuffer },
  ) => Promise<unknown>,
  observeApply: (phase: "before" | "after") => void,
) {
  const port = state.runner.merge;
  if (port === undefined) throw new Error("worker has no merge field port");
  return await Field.open<MergeDocScope<{ body?: string }>, "map">(
    port,
    { table: "documents", rowId: id, field: "body", kind: "doc" },
    async (update) => {
      observeApply("before");
      await mutate(documentBodyApply, { id, update });
      observeApply("after");
    },
  );
}

async function readBytes(
  field: Awaited<ReturnType<typeof openField>>,
  ref: ContainerRef<MergeDocScope<{ body?: string }>, "text">,
): Promise<number> {
  const opened = await field.container.get<"text">({ ref });
  if (!opened || opened.state !== "active") throw new Error("text container is unavailable");
  let cursor: string | null = null;
  let bytes = 0;
  do {
    const page = await opened.handle.list({ paginationOpts: { cursor, numItems: 64 } });
    for (const run of page.page) {
      if (/[^x]/.test(run.text)) throw new Error("field text changed");
      bytes += run.text.length;
    }
    cursor = page.isDone ? null : page.continueCursor;
  } while (cursor !== null);
  return bytes;
}
