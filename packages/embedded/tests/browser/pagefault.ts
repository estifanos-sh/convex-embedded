/**
 * Dedicated worker for the remote page commit fault, and for a close whose progress report is
 * answered only once the close has begun. A scripted loopback transport stands in for
 * the deployment's socket, speaking only the sync frames the driver needs: a `Transition` that
 * answers the replica's inbox subscription with no dirty pages, an `embedded:page` answer that
 * holds each opened page empty, and a `MutationResponse` plus covering `Transition` that applies
 * each push. The fault arms on the answer to a page `open`; the second commit-log write after it
 * is the page commit (the first is the page attempt), and it is either cut short or reported
 * longer than the bytes that all landed; either way the engine cuts the frame from its log. Every
 * settlement is the protocol fixture's applied `MutationResponse`, filled with what the request it
 * answers declares.
 */
import { makeFunctionReference } from "convex/server";

import { Pool } from "./harness/pool";
import { loadWorkerFixture, replyToWorkerRequest } from "./harness/worker";
import { WasmArtifact } from "../../src/browser/artifact";
import { Worker } from "../../src/browser/runtime";
import type { RemoteTransportHost } from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { drain as fold } from "../testkit/drain";

const createDocument = makeFunctionReference<
  "mutation",
  { slug: string; title: string; updatedAt: number },
  { _id: string }
>("documents:write");

const listDocuments = makeFunctionReference<"query", { limit: number }, unknown[]>(
  "documents:read",
);

export interface PageFaultRequest {
  fault: "short" | "overreported";
  phase: "fault" | "recover" | "malformed" | "closing" | "storeClosing";
  storageId: string;
  /** Local writes queued before the faulting session, and before the recovering one. */
  writes: { before: number; after: number };
}

export interface FaultResult {
  /** Documents the store held before the fault, by slug. */
  before: string[];
  /** Pushes this session sent, by mutation id, in wire order. */
  pushes: string[];
  /** How the store's pull ended once its page commit faulted. */
  pullError: { name: string; message: string } | undefined;
  /** The faulted page commit's log write: bytes asked for, stored, and reported. */
  write: { requested: number; stored: number; reported: number } | undefined;
  /** How the actor's run ended once the pull faulted, or that it was still running. */
  runError: string | undefined;
}

export interface PageRecoverResult {
  /** Documents the reopened store holds once replication drained, by slug. */
  after: string[];
  /** Pushes this session sent, by mutation id, in wire order. */
  pushes: string[];
  /** Wire events of this session, in order. */
  wire: string[];
}

/** A session closed while the deployment's answers to its close were held back. */
export interface ClosingResult {
  /** Wire events of the session, in order. */
  wire: string[];
  /** Frames the loopback held while the close was running, then delivered. */
  held: number;
}

/** How a session whose settlement names the wrong mutation ended, on each surface. */
export interface MalformedResult {
  pullError: string | undefined;
  runError: string | undefined;
}

const SCOPE = {
  hold: [{ args: { limit: 64 }, fn: "documents:read", resultCacheKey: "" }],
  release: [],
};

self.onmessage = (event: MessageEvent<PageFaultRequest>) => {
  const { phase } = event.data;
  replyToWorkerRequest(
    phase === "fault"
      ? fault(event.data)
      : phase === "recover"
        ? recover(event.data)
        : phase === "malformed"
          ? malformed(event.data)
          : closing(event.data, phase === "storeClosing"),
  );
};

function storagePath(storageId: string): string {
  return `convex-embedded-${storageId}.db`;
}

/** Faults the page commit and returns without closing: the caller terminates this worker. */
async function fault(request: PageFaultRequest): Promise<FaultResult> {
  const path = storagePath(request.storageId);
  const state = await Worker.open({
    ...(await loadWorkerFixture()),
    remote: true,
    storagePath: path,
  });
  for (let index = 0; index < request.writes.before; index += 1)
    await write(state, `before-${index}`);
  await fold(state.store);
  const before = await slugs(state);
  const loop = new Loopback(state);
  await start(state, loop);
  await drain(state, loop);
  const fixture = await loadWorkerFixture();
  const { files } = await WasmArtifact.metadata(fixture.wasm);
  let faulted: FaultResult["write"];
  let logWrites = 0;
  for (const suffix of files) {
    const slot = state.opfs.file(`${path}${suffix}`);
    if (slot === undefined) throw new Error(`no open handle for ${path}${suffix}`);
    const written = slot.write.bind(slot);
    slot.write = (buffer, options) => {
      if (!loop.armed || !Pool.log(Pool.held(slot))) return written(buffer, options);
      logWrites += 1;
      if (logWrites !== 2) return written(buffer, options);
      const stored = written(
        request.fault === "short" ? buffer.subarray(0, Math.floor(buffer.length / 2)) : buffer,
        options,
      );
      const reported = request.fault === "short" ? stored : buffer.length + 1;
      faulted = { requested: buffer.length, stored, reported };
      return reported;
    };
  }
  await state.store.remote?.scope.write(SCOPE);
  let pullError: FaultResult["pullError"];
  const deadline = getTimerTime() + 8_000;
  let after = 0;
  while (pullError === undefined && after < 2 && getTimerTime() < deadline) {
    try {
      await state.store.remote?.pull(true);
    } catch (error) {
      pullError =
        error instanceof Error
          ? { name: error.name, message: error.message }
          : { name: "unknown", message: String(error) };
    }
    if (faulted !== undefined) after += 1;
  }
  // The worker returns only once the actor has ended: a turn it ran after returning would land
  // before the caller terminates the worker or not, depending on load.
  const runError = await Promise.race([
    loop.run,
    new Promise<string>((resolve) => {
      setTimeout(() => resolve("the actor still runs after its indeterminate commit"), 5_000);
    }),
  ]);
  loop.close();
  return { before, pushes: loop.pushes, pullError, write: faulted, runError };
}

async function recover(request: PageFaultRequest): Promise<PageRecoverResult> {
  const state = await Worker.open({
    ...(await loadWorkerFixture()),
    remote: true,
    storagePath: storagePath(request.storageId),
  });
  try {
    for (let index = 0; index < request.writes.after; index += 1)
      await write(state, `after-${index}`);
    const loop = new Loopback(state);
    await start(state, loop);
    await state.store.remote?.scope.write(SCOPE);
    await drain(state, loop);
    return { after: await slugs(state), pushes: loop.pushes, wire: loop.wire };
  } finally {
    await state.store.remote?.close().catch(() => undefined);
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
}

async function write(state: Worker, slug: string): Promise<void> {
  await state.runner.mutation(
    createDocument,
    { slug, title: slug, updatedAt: 1 },
    {
      mutationId: `${slug}-${crypto.randomUUID()}`,
      mutationIsFresh: true,
      pushCall: { fn: "documents:write", rngSeed: crypto.randomUUID() },
    },
  );
}

async function slugs(state: Worker): Promise<string[]> {
  const documents = await state.runner.query(listDocuments, { limit: 64 });
  if (!Array.isArray(documents)) throw new Error("document query did not return an array");
  return documents
    .map((document) => (document as { slug?: unknown }).slug)
    .filter((slug): slug is string => typeof slug === "string")
    .sort();
}

async function start(state: Worker, loop: Loopback, operationTimeoutMs = 5_000): Promise<void> {
  const remote = state.store.remote;
  if (!remote) throw new Error("worker runtime has no remote support");
  await remote.start({
    operationTimeoutMs,
    receiveTimeoutMs: 50,
    moduleGraphHash: "browser-pagefault",
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: "browser-pagefault",
    transport: loop.transport,
    url: "https://loopback.invalid",
  });
  loop.run = state.store.binding.remoteRun?.().then(
    () => undefined,
    (error: unknown) => (error instanceof Error ? error.message : String(error)),
  );
}

/**
 * A close waits for the deployment to take its progress report, and every answer reaches the
 * actor through the store's transport ingress. The loopback holds its answers until the report
 * is on the wire, so they arrive while the close runs: an ingress that stops routing to the actor
 * once its close begins drops them. The operation timeout is set past any test's, so a dropped
 * answer leaves the close waiting for good instead of until a deadline.
 */
async function closing(request: PageFaultRequest, store: boolean): Promise<ClosingResult> {
  const state = await Worker.open({
    ...(await loadWorkerFixture()),
    remote: true,
    storagePath: storagePath(request.storageId),
  });
  try {
    await write(state, "closing-0");
    const remote = state.store.remote;
    if (!remote) throw new Error("worker runtime has no remote support");
    const loop = new Loopback(state);
    loop.holding = true;
    await start(state, loop, 2_000_000_000);
    await remote.pull(true);
    const closed = store ? state.store.close() : remote.close();
    while (!loop.wire.includes("progress")) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    const held = loop.release();
    await closed;
    return { held, wire: loop.wire };
  } finally {
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
}

/** A settlement naming another mutation must end the actor with its typed error, not a hang. */
async function malformed(request: PageFaultRequest): Promise<MalformedResult> {
  const state = await Worker.open({
    ...(await loadWorkerFixture()),
    remote: true,
    storagePath: storagePath(request.storageId),
  });
  try {
    await write(state, "malformed-0");
    const loop = new Loopback(state, "someone-else");
    await start(state, loop);
    let pullError: string | undefined;
    const deadline = getTimerTime() + 8_000;
    while (pullError === undefined && getTimerTime() < deadline) {
      await state.store.remote?.pull(true).catch((error: unknown) => {
        pullError = error instanceof Error ? error.message : String(error);
      });
    }
    return { pullError, runError: await loop.run };
  } finally {
    await state.store.remote?.close().catch(() => undefined);
    await state.store.close().catch(() => undefined);
    state.opfs.close();
  }
}

/** Pulls until a turn sends and receives nothing more, bounded by a deadline. */
async function drain(state: Worker, loop: Loopback): Promise<void> {
  const deadline = getTimerTime() + 8_000;
  let quiet = 0;
  while (quiet < 3 && getTimerTime() < deadline) {
    const sent = loop.sent;
    await state.store.remote?.pull(true);
    quiet = loop.sent === sent ? quiet + 1 : 0;
  }
}

/** The deployment's side of one socket session, scripted to the frames the driver sends. */
class Loopback {
  armed = false;
  sent = 0;
  /** How the actor's run promise settled: `undefined` when it resolved, its error otherwise. */
  run: Promise<string | undefined> | undefined;
  readonly pushes: string[] = [];
  readonly wire: string[] = [];
  /** While set, the frames the deployment answers with wait until {@link release}. */
  holding = false;
  private readonly held: unknown[] = [];
  private readonly deliver: (message: unknown) => void;
  private version = 0;
  /** Pages opened so far; a page id is apart from the sync versions. */
  private pages = 0;
  private querySet = 0;
  private open = true;
  readonly transport: RemoteTransportHost;

  /** `settles`, when given, is the mutation every settlement names instead of its own. */
  constructor(state: Worker, settles?: string) {
    const ingress = state.store.binding.remoteIngress;
    if (!ingress) throw new Error("worker runtime has no remote transport ingress");
    this.deliver = (message: unknown) => {
      if (this.holding) {
        this.held.push(message);
        return;
      }
      setTimeout(() => {
        if (this.open && !ingress.frame(JSON.stringify(message))) {
          throw new Error("loopback ingress refused a frame");
        }
      }, 0);
    };
    const deliver = this.deliver;
    this.transport = {
      armWake: ({ delayMs }) => {
        setTimeout(() => ingress.wake(), delayMs);
      },
      close: async () => {
        ingress.closed("loopback closed");
      },
      connect: async () => undefined,
      monotonicMs: () => performance.now(),
      nowMs: getTimerTime,
      runStoreJob: () => undefined,
      send: async ({ message }) => {
        this.sent += 1;
        const parsed = JSON.parse(message) as {
          args?: Array<{
            embeddedReplay?: ReplayRequest;
            request?: ReplayRequest & PageRequest;
          }>;
          modifications?: Array<{
            queryId?: number;
            type?: string;
            args?: Array<{ request?: PageRequest }>;
          }>;
          newVersion?: number;
          requestId?: number;
          type: string;
        };
        const page = parsed.args?.[0]?.request;
        if (parsed.type === "Mutation" && page !== undefined && PAGE_KINDS.has(page.kind ?? "")) {
          const end = this.advance();
          if (page.kind !== "close") {
            this.wire.push("page");
            this.armed = true;
          }
          deliver({
            ...APPLIED,
            requestId: parsed.requestId ?? 0,
            result:
              page.kind === "hold"
                ? { held: (page.registration?.pageIds ?? []).map((pageId) => ({ pageId })) }
                : { pages: this.answer(page) },
            ts: encodeTs(end),
          });
          deliver(transition(this.querySet, this.querySet, end - 1, end, []));
          return;
        }
        if (parsed.type === "Mutation") {
          const replay = parsed.args?.[0]?.embeddedReplay ?? parsed.args?.[0]?.request;
          const mutationId = replay?.mutationId;
          if (mutationId !== undefined) {
            this.pushes.push(mutationId);
            this.wire.push(`push:${mutationId}`);
          } else {
            this.wire.push("progress");
          }
          const end = this.advance();
          deliver({
            ...APPLIED,
            requestId: parsed.requestId ?? 0,
            result:
              replay === undefined || mutationId === undefined
                ? null
                : {
                    ...APPLIED.result,
                    inserts: (replay.inserts ?? []).map(({ ordinal, table }) => ({
                      ...APPLIED.result.inserts[0],
                      id: `${table}:${mutationId}:${ordinal}`,
                      ordinal,
                      table,
                    })),
                    merge: (replay.merge ?? []).map(
                      ({ effectId, field, hash, kind, rowId, table }) => ({
                        effectId,
                        field,
                        hash,
                        kind,
                        rowId,
                        table,
                      }),
                    ),
                    mutationId: settles ?? mutationId,
                  },
            ts: encodeTs(end),
          });
          deliver(transition(this.querySet, this.querySet, end - 1, end, []));
        }
        if (parsed.type === "ModifyQuerySet") {
          const base = this.querySet;
          this.querySet = parsed.newVersion ?? base;
          let answered = false;
          for (const modification of parsed.modifications ?? []) {
            if (modification.type !== "Add" || modification.queryId === undefined) continue;
            const end = this.advance();
            answered = true;
            deliver(
              transition(base, this.querySet, end - 1, end, [
                {
                  journal: null,
                  logLines: [],
                  queryId: modification.queryId,
                  type: "QueryUpdated",
                  // A watch answers its page as held, empty; the inbox lists no dirty page.
                  value: this.query(modification.args?.[0]?.request),
                },
              ]),
            );
          }
          if (!answered) {
            const end = this.advance();
            deliver(transition(base, this.querySet, end - 1, end, []));
          }
        }
      },
      sleep: ({ timeoutMs }) =>
        new Promise<void>((resolve) => {
          setTimeout(resolve, timeoutMs);
        }),
      upload: async () => {
        throw new Error("the page fault loopback serves no uploads");
      },
      download: async () => {
        throw new Error("the page fault loopback serves no downloads");
      },
    };
  }

  close(): void {
    this.open = false;
  }

  /**
   * The deployment's answer to one query: a watching replica's read of an open or re-run, with the
   * registration that names its pages; a watch of a page held empty; or the inbox, empty.
   */
  private query(request: PageRequest | undefined): unknown {
    if (request?.kind === "open" || request?.kind === "rerun") {
      const pages = this.answer(request);
      const pageIds = pages.map((page) => (page as { pageId: string }).pageId);
      return { pages, registration: { pageIds } };
    }
    if (request?.kind === "watch") {
      return this.answer({ kind: "rerun", pageIds: [request.pageId ?? ""] })[0] ?? { pageIds: [] };
    }
    return { pageIds: [] };
  }

  /** The deployment's answer to one `embedded:page` request: every page it names held empty. */
  private answer(request: PageRequest): unknown[] {
    if (request.kind === "close") return [{ pageId: request.pageId, closed: true }];
    const pageIds =
      request.kind === "rerun" ? (request.pageIds ?? []) : [`page-${(this.pages += 1)}`];
    return pageIds.map((pageId) => ({
      pageId,
      members: [],
      changes: [],
      merge: [],
      files: [],
      result: null,
      resultRows: [],
      removed: [],
      continueCursor: null,
    }));
  }

  /** Delivers every held frame and stops holding; answers how many there were. */
  release(): number {
    this.holding = false;
    const held = this.held.splice(0);
    for (const message of held) this.deliver(message);
    return held.length;
  }

  private advance(): number {
    this.version += 1;
    return this.version;
  }
}

/** The `embedded:page` request kinds; a push request's `kind` is `mutation` or `progress`. */
const PAGE_KINDS = new Set(["open", "rerun", "hold", "close"]);

interface PageRequest {
  kind?: string;
  pageId?: string;
  pageIds?: string[];
  registration?: { pageIds?: string[] };
}

interface ReplayRequest {
  inserts?: Array<{ ordinal: number; table: string }>;
  merge?: Array<{
    effectId: string;
    field: string;
    hash: string;
    kind: string;
    rowId: string;
    table: string;
  }>;
  mutationId?: string;
}

/** The applied settlement a hosted push answers with, as the native driver's ingress test sends it. */
const APPLIED = {
  type: "MutationResponse",
  requestId: 0,
  success: true,
  result: {
    mutationId: "mutation:1",
    outcome: "applied",
    result: null,
    inserts: [{ ordinal: 0, table: "documents", id: "documents:1" }],
    schedules: [],
    uploads: [],
    merge: [],
    authoritative: [],
  },
  ts: "AQAAAAAAAAA=",
  logLines: [],
};

function transition(
  baseQuerySet: number,
  querySet: number,
  start: number,
  end: number,
  modifications: unknown[],
) {
  return {
    clientClockSkew: null,
    endVersion: { identity: 0, querySet, ts: encodeTs(end) },
    modifications,
    serverTs: null,
    startVersion: { identity: 0, querySet: baseQuerySet, ts: encodeTs(start) },
    type: "Transition",
  };
}

function encodeTs(value: number): string {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, BigInt(value), true);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}
