import { getFunctionName, makeFunctionReference, type FunctionReference } from "convex/server";

import type { Field, MergeDocScope } from "../../src/runtime/field";
import type { ContainerRef, FieldValue } from "../../src/merge/binding";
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

type Token = { bytes: ArrayBuffer; key: string };
type Edited = Array<{ id: Token; kind?: string } | Token>;
const documentEditBody = makeFunctionReference<
  "mutation",
  { id: string; edits: unknown[] },
  Edited
>("documents:editBody");
const documentAppendTitle = makeFunctionReference<"mutation", { id: string; text: string }, null>(
  "documents:appendTitle",
);
const documentEdit = makeFunctionReference<
  "mutation",
  { id: string; body: unknown[]; title: string },
  Edited
>("documents:edit");
const CHUNK_BYTES = 16 * 1024;
const MAX_PEAK_KIB = 256 * 1024;
const TITLE = "paged field";

self.onmessage = (event: MessageEvent<Request>) => {
  replyToWorkerRequest(measure(event.data));
};

/**
 * One edit in the order the leader committed it: the follower makes exactly this sequence through
 * the same application mutations, into its own body text, so it holds what the leader holds.
 */
type Applied =
  | { kind: "body"; length: number }
  | { kind: "title"; text: string }
  | { kind: "transaction"; length: number; title: string };

const append = (target: Token, length: number) => [
  { verb: "text.insert", target, at: { type: "end" }, text: "x".repeat(length) },
];

/** Creates the body's text container and publishes it under `body`, answering its identity. */
async function created(
  mutate: (ref: FunctionReference<"mutation">, args: Record<string, unknown>) => Promise<unknown>,
  id: string,
): Promise<Token> {
  const [text] = forged<Edited>(
    await mutate(documentEditBody, {
      id,
      edits: [
        { verb: "text" },
        { verb: "map.assign", target: "root", key: "body", value: { ref: 0 } },
      ],
    }),
  );
  if (text === undefined || !("id" in text)) throw new Error("no body text created");
  return text.id;
}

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
    body = await openBody(state, id);
    title = await openTitle(state, id);
    phase = "container create";
    const text = await created(mutate, id);
    const ref = { id: forged<ContainerRef<Scope, "text">["id"]>(text), kind: "text" as const };
    const insert = async (length: number) => {
      beforeApplyKiB = leader.buffer.byteLength / 1024;
      // A refused edit is the application's own mutation throwing inside its transaction: the
      // store commits nothing, so the authored group must not exist afterwards.
      await mutate(documentEditBody, { id: refuse ? missing : id, edits: append(text, length) });
      applied.push({ kind: "body", length });
      afterApplyKiB = leader.buffer.byteLength / 1024;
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
          await insert(length);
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
      await insert(length);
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
    await mutate(documentEdit, { id, body: append(text, CHUNK_BYTES), title: TITLE });
    applied.push({ kind: "transaction", length: CHUNK_BYTES, title: TITLE });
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
    body = await openBody(state, id);
    title = await openTitle(state, id);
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
    body = await openBody(state, id);
    title = await openTitle(state, id);
    if ((await readTitle(title)) !== "") throw new Error("the follower's title is not empty");
    const followerStarted = performance.now();
    const followed = await created(mutate, id);
    const followedRef = {
      id: forged<ContainerRef<Scope, "text">["id"]>(followed),
      kind: "text" as const,
    };
    for (const [index, entry] of applied.entries()) {
      phase = `follower apply ${index} ${entry.kind}`;
      if (entry.kind === "body")
        await mutate(documentEditBody, { id, edits: append(followed, entry.length) });
      else if (entry.kind === "title") await mutate(documentAppendTitle, { id, text: entry.text });
      else
        await mutate(documentEdit, {
          id,
          body: append(followed, entry.length),
          title: entry.title,
        });
      followerPeakKiB = Math.max(followerPeakKiB, follower.buffer.byteLength / 1024);
    }
    const followerApplyMs = performance.now() - followerStarted;
    phase = "follower read";
    const follow = {
      applyMs: followerApplyMs,
      bytes: await readBytes(body, followedRef),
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
      follower: follow,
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

/** A field's read handle as the runner opens one: it hears the runner's own commits. */
function fields(state: Worker) {
  const field = state.runner.field;
  if (field === undefined) throw new Error("worker has no merge field port");
  return field;
}

async function openBody(state: Worker, id: string): Promise<Field<Scope, "map">> {
  return await fields(state).open<Scope, "map", FieldValue<Scope>>({
    table: "documents",
    rowId: id,
    field: "body",
    kind: "doc",
  });
}

async function openTitle(state: Worker, id: string): Promise<Field<unknown, "text">> {
  return await fields(state).open<unknown, "text", FieldValue<unknown>>({
    table: "documents",
    rowId: id,
    field: "title",
    kind: "text",
  });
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
