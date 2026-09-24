import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";

import { Field, type MergeDocScope } from "../../src/runtime/field";
import { Transaction } from "../../src/runtime/transact";
import type { ContainerRef, FieldValue } from "../../src/merge/binding";
import type { PlanGroup } from "../../src/merge/plan";
import { Worker } from "../../src/browser/runtime";
import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
import { hostedId, localIdForIndex } from "../testkit/id";
import { forged } from "../testkit/value";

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
  refusal: { rejected: boolean; heldBytes: number; retried: boolean };
  transaction: { bodyBytes: number; title: string; ms: number };
  reopenMs: number;
  reopenedKiB: number;
  follower: { applyMs: number; bytes: number; title: string; peakKiB: number };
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

type Scope = MergeDocScope<{ body?: string }>;

const documentBodyApply = makeFunctionReference<
  "mutation",
  { id: string; update: ArrayBuffer },
  null
>("documents:bodyApply");
const documentTitleApply = makeFunctionReference<
  "mutation",
  { id: string; update: ArrayBuffer },
  null
>("documents:titleApply");
const documentTransactionApply = makeFunctionReference<
  "mutation",
  { id: string; body: ArrayBuffer; title: ArrayBuffer },
  null
>("documents:transactionApply");
const CHUNK_BYTES = 16 * 1024;
const MAX_PEAK_KIB = 256 * 1024;
const TITLE = "paged field";

self.onmessage = (event: MessageEvent<Request>) => {
  replyToWorkerRequest(measure(event.data));
};

/**
 * One forwarded update in the order the leader committed it: the follower replays exactly this
 * sequence through the same product apply path, as a replica receiving the leader's groups.
 */
type Applied =
  | { kind: "body"; update: ArrayBuffer }
  | { kind: "title"; update: ArrayBuffer }
  | { kind: "transaction"; body: ArrayBuffer; title: ArrayBuffer };

async function measure(request: Request): Promise<Result> {
  const original = WebAssembly.Memory;
  let memory: WebAssembly.Memory | undefined;
  let memoryConstructions = 0;
  const constructions = () => memoryConstructions;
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
  const open = async (path: string) =>
    await Worker.open({
      localModules,
      manifest: embeddedManifest,
      moduleGraphHash,
      modules,
      storagePath: path,
      storeSchema,
      wasm,
    });
  let state: Worker | undefined;
  let body: Field<Scope, "map"> | undefined;
  let title: Field<unknown, "text"> | undefined;
  let phase = "open";
  let mutationId = 0;
  const mutate = async (
    ref: FunctionReference<"mutation">,
    args: Record<string, unknown>,
  ): Promise<unknown> => {
    if (state === undefined) throw new Error("no store is open");
    return await state.runner.mutation(ref, args, {
      mutationIsFresh: true,
      mutationId: `${request.storageId}:${++mutationId}`,
      pushCall: { fn: getFunctionName(ref), rngSeed: crypto.randomUUID() },
    });
  };
  try {
    state = await open(storagePath);
    let opened = memory;
    if (opened === undefined) throw new Error("WASM memory was not constructed");
    const leader = opened;
    const initialKiB = leader.buffer.byteLength / 1024;
    let peakKiB = initialKiB;
    const sample = () => {
      peakKiB = Math.max(peakKiB, leader.buffer.byteLength / 1024);
    };
    let beforeApplyKiB = 0;
    let afterApplyKiB = 0;
    const applied: Applied[] = [];
    let refuse = false;
    const missing = localIdForIndex("documents", 424242);
    phase = "seed";
    const id = localIdForIndex("documents", 31337);
    const convexId = hostedId();
    await seed(state, id, convexId, request.storageId);
    phase = "field open";
    body = await openBody(state, id, async (update) => {
      beforeApplyKiB = leader.buffer.byteLength / 1024;
      // A refused apply is the application's own mutation throwing inside its transaction: the
      // store commits nothing, so the authored group must not exist afterwards.
      await mutate(documentBodyApply, { id: refuse ? missing : id, update });
      applied.push({ kind: "body", update: update.slice(0) });
      afterApplyKiB = leader.buffer.byteLength / 1024;
    });
    title = await openTitle(state, id, async (update) => {
      await mutate(documentTitleApply, { id, update });
      applied.push({ kind: "title", update: update.slice(0) });
    });
    phase = "container create";
    const created = await body.author((group) => {
      const text = group.text();
      group.map.assign({ target: group.root, key: "body", value: text });
      return text;
    });
    const ref = { id: created.result, kind: "text" as const };
    const insert =
      (length: number) =>
      (group: PlanGroup<"map", FieldValue<Scope>>): null => {
        group.text.insert({ target: ref.id, at: { type: "end" }, text: "x".repeat(length) });
        return null;
      };
    const groups = Math.ceil(request.bytes / CHUNK_BYTES);
    const refusedAt = Math.floor(groups / 2);
    const refusal = { rejected: false, heldBytes: -1, retried: false };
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
      if (index === refusedAt) {
        phase = "refusal";
        refuse = true;
        try {
          await body.author(insert(length));
        } catch {
          refusal.rejected = true;
        } finally {
          refuse = false;
        }
        refusal.heldBytes = await readBytes(body, ref);
        phase = "retry";
      }
      beforeAuthorKiB = leader.buffer.byteLength / 1024;
      const started = performance.now();
      await body.author(insert(length));
      if (index === refusedAt) refusal.retried = true;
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
    if ((await readBytes(body, ref)) !== request.bytes) throw new Error("field length changed");
    const readMs = performance.now() - readStarted;

    phase = "transaction";
    const transactionStarted = performance.now();
    const transaction = new Transaction({
      mutation: async <Args extends Record<string, unknown>, Result>(
        mutation: FunctionReference<"mutation", "public", Args, Result>,
        args: Args,
      ): Promise<Result> => {
        const result = await mutate(mutation, args);
        const { body: bodyUpdate, title: titleUpdate } = args;
        if (bodyUpdate instanceof ArrayBuffer && titleUpdate instanceof ArrayBuffer)
          applied.push({
            kind: "transaction",
            body: bodyUpdate.slice(0),
            title: titleUpdate.slice(0),
          });
        return forged<Result>(result);
      },
    });
    const bodyStaged = transaction.stage(body, insert(CHUNK_BYTES));
    const titleStaged = transaction.stage(title, (group) => {
      group.text.insert({ target: group.root, at: { type: "end" }, text: TITLE });
      return null;
    });
    await transaction.commit(documentTransactionApply, {
      id,
      body: (await bodyStaged).update,
      title: (await titleStaged).update,
    });
    const transactionMs = performance.now() - transactionStarted;
    sample();
    const total = request.bytes + CHUNK_BYTES;
    const transacted = {
      bodyBytes: await readBytes(body, ref),
      title: await readTitle(title),
      ms: transactionMs,
    };
    await body.flush();
    phase = "first close";
    progress(groups);
    await title.close();
    title = undefined;
    await body.close();
    body = undefined;
    await state.close();
    state = undefined;
    sample();
    opened = undefined;

    const reopenStarted = performance.now();
    phase = "reopen";
    progress(groups);
    state = await open(storagePath);
    const reopenMs = performance.now() - reopenStarted;
    const reopened = memory;
    if (reopened === undefined || constructions() !== 2)
      throw new Error("fresh reopen did not construct a new WASM memory");
    body = await openBody(state, id, async (update) => {
      await mutate(documentBodyApply, { id, update });
    });
    title = await openTitle(state, id, async () => undefined);
    if ((await readBytes(body, ref)) !== total) throw new Error("reopened field length changed");
    const reopenedTitle = await readTitle(title);
    if (reopenedTitle !== TITLE)
      throw new Error(
        `reopened title changed: ${JSON.stringify(reopenedTitle)} after ${JSON.stringify(transacted.title)}`,
      );
    const reopenedKiB = reopened.buffer.byteLength / 1024;
    await title.close();
    title = undefined;
    await body.close();
    body = undefined;
    await state.close();
    state = undefined;

    phase = "follower";
    progress(groups);
    state = await open(`convex-embedded-${request.storageId}-follower.db`);
    const follower = memory;
    if (follower === undefined || constructions() !== 3)
      throw new Error("the follower did not construct its own WASM memory");
    let followerPeakKiB = follower.buffer.byteLength / 1024;
    await seed(state, id, convexId, `${request.storageId}-follower`);
    // The follower is an open editor on the same row: it reads both fields before any group
    // reaches it, as a device showing the document does.
    body = await openBody(state, id, async () => undefined);
    title = await openTitle(state, id, async () => undefined);
    if ((await readTitle(title)) !== "") throw new Error("the follower's title is not empty");
    const followerStarted = performance.now();
    for (const [index, entry] of applied.entries()) {
      phase = `follower apply ${index} ${entry.kind}`;
      if (entry.kind === "body") await mutate(documentBodyApply, { id, update: entry.update });
      else if (entry.kind === "title")
        await mutate(documentTitleApply, { id, update: entry.update });
      else await mutate(documentTransactionApply, { id, body: entry.body, title: entry.title });
      followerPeakKiB = Math.max(followerPeakKiB, follower.buffer.byteLength / 1024);
    }
    const followerApplyMs = performance.now() - followerStarted;
    phase = "follower read";
    const followed = {
      applyMs: followerApplyMs,
      bytes: await readBytes(body, ref),
      title: await readTitle(title),
      peakKiB: followerPeakKiB,
    };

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
      refusal,
      transaction: transacted,
      reopenMs,
      reopenedKiB,
      follower: followed,
    };
  } catch (error) {
    throw new Error(`${phase}: ${error instanceof Error ? error.message : String(error)}`);
  } finally {
    await title?.close();
    await body?.close();
    await state?.close();
    Object.defineProperty(WebAssembly, "Memory", {
      configurable: true,
      value: original,
      writable: true,
    });
  }
}

/** The row as the hosted deployment disclosed it; leader and follower hold the same hosted row. */
async function seed(state: Worker, id: string, convexId: string, slug: string): Promise<void> {
  await state.store.commit(
    {
      deletes: [],
      docWrites: [
        {
          table: "documents",
          id,
          data: { body: {}, slug, title: "", updatedAt: 1 },
          cols: { idx_slug: slug, idx_updated_at: 1 },
          creationTime: 1,
        },
      ],
      idMappings: [
        {
          table: "documents",
          localId: id,
          convexId,
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    },
    { changes: "omit", source: "remote" },
  );
}

function port(state: Worker) {
  const merge = state.runner.merge;
  if (merge === undefined) throw new Error("worker has no merge field port");
  return merge;
}

async function openBody(
  state: Worker,
  id: string,
  apply: (update: ArrayBuffer) => Promise<void>,
): Promise<Field<Scope, "map">> {
  return await Field.open<Scope, "map">(
    port(state),
    { table: "documents", rowId: id, field: "body", kind: "doc" },
    apply,
  );
}

async function openTitle(
  state: Worker,
  id: string,
  apply: (update: ArrayBuffer) => Promise<void>,
): Promise<Field<unknown, "text">> {
  return await Field.open<unknown, "text">(
    port(state),
    { table: "documents", rowId: id, field: "title", kind: "text" },
    apply,
  );
}

async function readBytes(
  field: Field<Scope, "map">,
  ref: ContainerRef<Scope, "text">,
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

async function readTitle(field: Field<unknown, "text">): Promise<string> {
  let cursor: string | null = null;
  let text = "";
  do {
    const page = await field.root.list({ paginationOpts: { cursor, numItems: 64 } });
    for (const run of page.page) text += run.text;
    cursor = page.isDone ? null : page.continueCursor;
  } while (cursor !== null);
  return text;
}
