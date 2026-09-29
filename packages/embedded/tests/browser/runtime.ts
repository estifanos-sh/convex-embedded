import { makeFunctionReference } from "convex/server";
import { afterEach, describe, expect, test, vi } from "vitest";
import { commands } from "vitest/browser";

import type { EmbeddedConnectionState } from "../../src/runtime/connection";
import { Trace, type Span } from "../../src/runtime/trace";
import type { BootResult, WriteFaultResult } from "./boot";
import type {
  ClosingResult,
  FaultResult,
  MalformedResult,
  PageFaultRequest,
  PageRecoverResult,
} from "./pagefault";
import { defineLocal, EMBEDDED_LOCAL_REFERENCE, Local } from "../../src/local/internal";
import { getTimerTime } from "../../src/lib/time";
import { browserStorageId, browserStoragePath } from "../../src/browser/storage";
import { read as readTime } from "../testkit/time";
import schema from "./convex/schema";
import { first, keyed, nested } from "./local/clone";
import { documentCount } from "./local/insights";
import { documentTitles, scope } from "./local/mixed";
import { failingSetup, otherSetup, setup } from "./local/setup";
import { timestamp } from "./local/timestamp";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

/** A test that replicates through the configured deployment; without one it is skipped. */
const hosted = test.skipIf(!__CONVEX_EMBEDDED_HOSTED_URL__?.trim());

const createDocument = makeFunctionReference<
  "mutation",
  { slug?: string; title?: string; updatedAt?: number },
  DocumentRow
>("documents:write");
const spliceDocumentTitle = makeFunctionReference<
  "mutation",
  { id: string; splices: { delete: number; index: number; insert: string }[] },
  DocumentRow
>("documents:write");
const removeDocument = makeFunctionReference<"mutation", { id: string }, null>("documents:del");
const listDocuments = makeFunctionReference<
  "query",
  { limit?: number; prefix?: string },
  DocumentRow[]
>("documents:read");
const getDocument = makeFunctionReference<"query", { id: string }, DocumentRow[]>("documents:read");
const generateUploadUrl = makeFunctionReference<"mutation", Record<string, never>, string>(
  "files:generateUploadUrl",
);
const storageMetadata = makeFunctionReference<
  "query",
  { storageId: string },
  { contentType?: string; size: number } | null
>("files:metadata");
const fileUrl = makeFunctionReference<"query", { storageId: string }, string | null>("files:url");

interface DocumentRow {
  _creationTime: number;
  _id: string;
  slug: string;
  title: string;
  updatedAt: number;
}

interface DocumentClient extends RuntimeClient {
  mutation(
    name: typeof createDocument,
    args: { slug?: string; title?: string; updatedAt?: number },
  ): Promise<DocumentRow>;
  mutation(
    name: typeof spliceDocumentTitle,
    args: { id: string; splices: { delete: number; index: number; insert: string }[] },
  ): Promise<DocumentRow>;
  mutation(name: typeof removeDocument, args: { id: string }): Promise<null>;
  query(
    name: typeof listDocuments,
    args: { limit?: number; prefix?: string },
  ): Promise<DocumentRow[]>;
  watch(
    name: typeof getDocument,
    args: { id: string },
  ): {
    localQueryResult(): DocumentRow[] | undefined;
    onUpdate(onUpdate: () => void, onError?: (error: unknown) => void): () => void;
  };
  watch(
    name: typeof listDocuments,
    args: { limit?: number; prefix?: string },
  ): {
    localQueryResult(): DocumentRow[] | undefined;
    onUpdate(onUpdate: () => void, onError?: (error: unknown) => void): () => void;
  };
}

interface RuntimeClient {
  close(): Promise<void>;
  open(): Promise<void>;
  readonly trace: { subscribe(listener: (span: Span) => void): () => void };
  readonly connection: {
    get(): EmbeddedConnectionState;
    subscribe(listener: (state: EmbeddedConnectionState) => void): () => void;
  };
  readonly devtools: {
    readonly resettable: boolean;
    resetLocalStore(): Promise<void>;
    rows(table: string, cursor: string | null): Promise<{ rows: Record<string, unknown>[] }>;
  };
}

/** A remote turn or replication transition, in the shape the assertions below read. */
interface RemoteRecord {
  error?: string;
  status?: string;
  tick?: Partial<RemoteTick>;
}

function remote(client: RuntimeClient, into: RemoteRecord[]): () => void {
  const number = (span: Span, key: string): number | undefined => {
    const value = span.attributes[key];
    return typeof value === "number" ? value : undefined;
  };
  const stopTrace = client.trace.subscribe((span) => {
    if (span.name !== "remote.tick" || span.end === undefined) return;
    const error = span.attributes.error;
    into.push({
      ...(span.error === undefined && typeof error !== "string"
        ? {}
        : { error: span.error ?? String(error) }),
      tick: {
        pushAttempted: number(span, "push.attempted"),
        pushAccepted: number(span, "push.accepted"),
        pushConflicts: number(span, "push.conflicts"),
        pushFailed: number(span, "push.failed"),
        pushRebases: number(span, "push.rebases"),
      },
    });
  });
  const stopConnection = client.connection.subscribe(({ replication }) => {
    if (replication.status === "online") {
      into.push({ status: replication.sync === "idle" ? "idle" : "tick" });
    } else {
      into.push({
        status: replication.status,
        ...("error" in replication ? { error: replication.error.message } : {}),
      });
    }
  });
  return () => {
    stopTrace();
    stopConnection();
  };
}

/** The store's id mappings for one local row, as the devtools data tab pages them. */
async function idMappings(client: RuntimeClient, localId?: string): Promise<unknown[]> {
  const { rows } = await client.devtools.rows("_id_mappings", null);
  return localId === undefined ? rows : rows.filter((row) => row.localId === localId);
}

interface OrphanClient {
  query(fn: unknown, args: Record<string, never>): Promise<unknown>;
}

interface LocalInsightsClient extends RuntimeClient {
  mutation(
    name: typeof createDocument,
    args: { slug?: string; title?: string; updatedAt?: number },
  ): Promise<DocumentRow>;
  query(name: typeof documentCount, args: Record<string, never>): Promise<number>;
  query(name: typeof documentTitles, args: Record<string, never>): Promise<string[]>;
  watch(
    name: typeof documentCount,
    args: Record<string, never>,
  ): {
    localQueryResult(): number | undefined;
    onUpdate(onUpdate: () => void, onError?: (error: unknown) => void): () => void;
  };
}

const clients = new Set<RuntimeClient>();

afterEach(async () => {
  const openClients = [...clients];
  clients.clear();
  await Promise.all(openClients.map((client) => client.close()));
});

interface AutoDrainResult {
  drained: boolean;
  mappedStorageId?: string;
  mappingState?: string;
  uploadCalls: number;
}

type AutoDrainMessage = { error: string; ok: false } | { ok: true; result: AutoDrainResult };

interface WalResult {
  rowsAfterReopen: number;
  rowsBefore: number;
  logAfter: number;
  logBefore: number;
}

type WalMessage = { error: string; ok: false } | { ok: true; result: WalResult };
type CrashMessage =
  | { error: string; ok: false }
  | { ok: true; result: { rows: number; rowsAfterWrite: number } };

describe("browser runtime", () => {
  test("watched query rows cross a real Worker.postMessage round trip intact", async () => {
    const { convex, created } = await cloneClient("clone-safe");
    await using echo = new Echo();
    const shapes: Array<[string, unknown]> = [
      ["list, body disclosure-hidden", await watched(convex, "list", listDocuments, {})],
      ["single", await watched(convex, "single", getDocument, { id: created._id })],
      ["row", await watched(convex, "row", first, {})],
      ["frozen nested", await watched(convex, "nested", nested, {})],
    ];
    for (const [shape, value] of shapes) await echo.check(shape, value);
    const [, list] = shapes[0] ?? [];
    for (const row of list as DocumentRow[]) expect(Object.keys(row)).not.toContain("body");
  });

  test("a watched row whose own keys an object prototype also names crosses a worker as data", async () => {
    const { convex } = await cloneClient("clone-keys");
    await using echo = new Echo();
    const value = await watched(convex, "keyed", keyed, {});
    await echo.check("prototype-named keys", value);
    expect(Object.getOwnPropertyNames(value).sort()).toEqual([
      "__proto__",
      "constructor",
      "prototype",
    ]);
  });

  test("opens through a typed setup action and rejects a distinct failing setup", async () => {
    useIsolatedBrowserStorage("setup-success");
    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const client = track(new ConvexEmbeddedClient());
    const initialSetup = setup as unknown as Parameters<typeof client.open>[0];
    const mismatchSetup = otherSetup as Parameters<typeof client.open>[0];
    await expect(client.query(documentTitles, {})).rejects.toMatchObject({
      code: "EMBEDDED_NOT_OPEN",
    });
    await Promise.all([client.open(initialSetup), client.open(initialSetup)]);
    await expect(client.open(mismatchSetup)).rejects.toMatchObject({
      code: "EMBEDDED_OPEN_MISMATCH",
    });
    await expect(client.query(documentTitles, {})).resolves.toEqual([]);

    useIsolatedBrowserStorage("setup-failure");
    const failing = track(new ConvexEmbeddedClient());
    await expect(
      failing.open(failingSetup as unknown as Parameters<typeof failing.open>[0]),
    ).rejects.toThrow("browser setup failed");
    await failing.close();
    clients.delete(failing);

    const reopened = await openClient(new ConvexEmbeddedClient());
    await expect(reopened.query(documentTitles, {})).resolves.toEqual([]);
  });

  test("resolves commit timestamps through packaged WASM and preserves the floor across reopen", async () => {
    useIsolatedBrowserStorage("commit-timestamp");
    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const client = await openClient(new ConvexEmbeddedClient());
    expect(client.connection.get().local).toEqual({
      persistence: "durable",
      status: "ready",
    });
    const first = await client.mutation(timestamp, {});
    const second = await client.mutation(timestamp, {});

    if (typeof first !== "bigint" || typeof second !== "bigint") {
      throw new Error("committed timestamps must resolve to bigint values");
    }
    expect(second).toBeGreaterThan(first);

    await client.close();
    clients.delete(client);
    const reopened = await openClient(new ConvexEmbeddedClient());
    expect(reopened.connection.get().local).toEqual({
      persistence: "durable",
      status: "ready",
    });
    const third = await reopened.mutation(timestamp, {});
    if (typeof third !== "bigint") throw new Error("reopened timestamp must resolve to a bigint");
    expect(third).toBeGreaterThan(second);
  });

  test("runs packaged browser client through worker, WASM, OPFS, and virtual Convex modules", async () => {
    useIsolatedBrowserStorage("runtime");
    await mark("start");
    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const prefix = `runtime-${getTimerTime()}-${Math.random().toString(36).slice(2)}:`;
    await mark("construct clients", { prefix });
    const convexA = await openClient(new ConvexEmbeddedClient());
    const convexB = await openClient(new ConvexEmbeddedClient());
    expect(convexA.connection.get().local).toEqual({
      persistence: "durable",
      status: "ready",
    });
    expect(convexB.connection.get().local).toEqual({
      persistence: "durable",
      status: "ready",
    });

    await mark("first mutation");
    await writeDocument(convexA, `${prefix}hi`, "first mutation");
    await mark("first query from second client");
    await expectPrefixedDocuments(convexB, prefix, ["hi"]);

    await mark("watch start from second client");
    const watch = convexB.watch(listDocuments, {});
    let updateCount = 0;
    let resolveUpdate: (() => void) | undefined;
    const nextUpdate = () =>
      new Promise<void>((resolve) => {
        resolveUpdate = resolve;
      });
    const stop = watch.onUpdate(() => {
      updateCount += 1;
      resolveUpdate?.();
      resolveUpdate = undefined;
    });
    await waitFor(() =>
      expect(documentSuffixes(watch.localQueryResult() ?? [], prefix)).toEqual(["hi"]),
    );

    await mark("second mutation from first client");
    const changed = nextUpdate();
    await writeDocument(convexA, `${prefix}again`, "second mutation");
    await withTimeout(changed, "watch update");
    await waitFor(() =>
      expect(documentSuffixes(watch.localQueryResult() ?? [], prefix)).toEqual(["again", "hi"]),
    );
    expect(updateCount).toBeGreaterThanOrEqual(2);

    await mark("close first client");
    await withTimeout(convexA.close(), "close first client");
    clients.delete(convexA);

    await mark("third mutation from second client");
    await writeDocument(convexB, `${prefix}after-close`, "third mutation");
    await waitFor(() =>
      expect(documentSuffixes(watch.localQueryResult() ?? [], prefix)).toEqual([
        "after-close",
        "again",
        "hi",
      ]),
    );

    await mark("close second client");
    stop();
    await withTimeout(convexB.close(), "close second client");
    clients.delete(convexB);

    await mark("reopen");
    const reopened = await openClient(new ConvexEmbeddedClient());
    expect(reopened.connection.get().local).toEqual({
      persistence: "durable",
      status: "ready",
    });
    await expectPrefixedDocuments(reopened, prefix, ["after-close", "again", "hi"]);
  }, 45_000);

  test("devtools resets an incompatible local OPFS store and reopens it", async () => {
    useIsolatedBrowserStorage("devtools-reset-incompatible");
    const root = await navigator.storage.getDirectory();
    const file = await root.getFileHandle(browserStoragePath(browserStorageId()), { create: true });
    const writable = await file.createWritable();
    // A SQL database's header: bytes the engine's file pool never wrote, so it refuses the store.
    await writable.write(new TextEncoder().encode("SQLite format 3\0"));
    await writable.close();

    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const client = track(new ConvexEmbeddedClient());
    await expect(withTimeout(client.open(), "incompatible local store open")).rejects.toMatchObject(
      {
        code: "EMBEDDED_STORE_INCOMPATIBLE",
      },
    );
    expect(client.devtools.resettable).toBe(true);
    await withTimeout(client.devtools.resetLocalStore(), "reset incompatible local store");
    expect(client.connection.get().local.status).toBe("ready");
    const title = `fresh-after-reset-${getTimerTime()}`;
    await withTimeout(
      client.mutation(createDocument, { slug: title, title, updatedAt: getTimerTime() }),
      "fresh local write after reset",
    );
    await expect(
      withTimeout(client.query(listDocuments, {}), "fresh local read after reset"),
    ).resolves.toEqual(expect.arrayContaining([expect.objectContaining({ title })]));
    await expect(client.devtools.rows("documents", null)).resolves.toMatchObject({
      rows: [expect.objectContaining({ title })],
    });
  });

  test("takes local mutations while the configured browser remote is unreachable", async () => {
    useIsolatedBrowserStorage("dead-remote");
    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const convex = track(new ConvexEmbeddedClient({ url: "http://127.0.0.1:3214" }));
    const opened = convex.open();
    const remoteEvents: RemoteRecord[] = [];
    remote(convex, remoteEvents);

    expect(convex.connection.get()).toMatchObject({
      local: { status: "starting" },
      replication: { status: "starting" },
    });
    await opened;
    const prefix = `dead-remote-${getTimerTime()}-${Math.random().toString(36).slice(2)}:`;
    await writeDocument(convex, `${prefix}first`);
    await expectPrefixedDocuments(convex, prefix, ["first"]);
    expect(convex.connection.get().local.status).toBe("ready");
    expect(convex.connection.get().replication.status).not.toBe("disabled");
    await delay(100);

    const connection = convex.connection.get();
    if (connection.replication.status === "error") {
      expect(connection.replication.error.message).toBeTypeOf("string");
    } else {
      expect("error" in connection.replication).toBe(false);
    }
    expect(remoteEvents.length).toBeGreaterThan(0);
    expect(remoteEvents.some((event) => event.status === "idle")).toBe(false);
  });

  test("uploads files through explicit local embedded upload fetch", async () => {
    useIsolatedBrowserStorage("upload");
    const { ConvexEmbeddedClient, UploadFetch } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const convex = await openClient(new ConvexEmbeddedClient());
    const upload = new UploadFetch(convex);
    const uploadUrl = await withTimeout(
      convex.mutation(generateUploadUrl, {}),
      "generate upload url",
    );

    const rejected = await upload.fetch(uploadUrl, { method: "GET" });
    expect(rejected.status).toBe(405);

    const uploaded = await upload.fetch(uploadUrl, {
      body: new Blob(["hello"], { type: "text/plain" }),
      method: "POST",
    });
    expect(uploaded.status).toBe(200);
    const { storageId } = (await uploaded.json()) as { storageId: string };
    expect(storageId.startsWith("_storage|")).toBe(true);

    const reused = await upload.fetch(uploadUrl, {
      body: new Blob(["again"], { type: "text/plain" }),
      method: "POST",
    });
    expect(reused.status).toBe(404);
    await expect(convex.query(storageMetadata, { storageId })).resolves.toMatchObject({
      contentType: "text/plain",
      size: 5,
    });
    await expect(convex.query(fileUrl, { storageId })).resolves.toMatch(/^blob:/);
  });

  test("executes a device-only module through a direct import", async () => {
    useIsolatedBrowserStorage("local-direct");
    expect(typeof (documentCount as unknown as { handler?: unknown }).handler).toBe("function");
    expect(scope).toBe("device");
    expect(Local.decode(documentCount)?.[EMBEDDED_LOCAL_REFERENCE]).toBe(
      "local/insights:documentCount",
    );
    expect(Local.decode(documentTitles)?.[EMBEDDED_LOCAL_REFERENCE]).toBe(
      "local/mixed:documentTitles",
    );
    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const convex = (await openClient(new ConvexEmbeddedClient())) as unknown as LocalInsightsClient;
    await expect(withTimeout(convex.query(documentCount, {}), "local query")).resolves.toBe(0);
    const watch = convex.watch(documentCount, {});
    const updated = new Promise<void>((resolve) => {
      const stop = watch.onUpdate(() => {
        if (watch.localQueryResult() === 1) {
          stop();
          resolve();
        }
      });
    });
    await withTimeout(
      convex.mutation(createDocument, {
        slug: `local-direct-${getTimerTime()}`,
        title: "direct",
      }),
      "create document",
    );
    await withTimeout(updated, "local watch update");
    await expect(
      withTimeout(convex.query(documentCount, {}), "local query after write"),
    ).resolves.toBe(1);
    await expect(
      withTimeout(convex.query(documentTitles, {}), "mixed module local query"),
    ).resolves.toEqual(["direct"]);

    const orphan = defineLocal(schema).query({ args: {}, handler: async () => 0 });
    await expect(
      withTimeout(
        (convex as unknown as OrphanClient).query(orphan, {}),
        "unregistered local query",
      ),
    ).rejects.toThrow(expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }));
  });

  test("auto-drains a staged upload during a worker replication tick", async () => {
    const storageId = `auto-drain-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const worker = new Worker(new URL("./autodrain.ts", import.meta.url), { type: "module" });
    try {
      const message = await withTimeout(
        new Promise<AutoDrainMessage>((resolve, reject) => {
          worker.onmessage = (event: MessageEvent<AutoDrainMessage>) => resolve(event.data);
          worker.onerror = (event) => reject(new Error(event.message || "auto-drain worker error"));
          worker.postMessage({ storageId });
        }),
        "auto-drain worker run",
      );
      if (!message.ok) throw new Error(message.error);
      const result = message.result;
      expect(result.drained).toBe(true);
      expect(result.uploadCalls).toBeGreaterThanOrEqual(1);
      expect(result.mappingState).toBe("mapped");
      expect((result.mappedStorageId ?? "").length).toBeGreaterThan(0);
    } finally {
      worker.terminate();
    }
  }, 45_000);

  test.each(["short", "overreported"] as const)(
    "recovers a %s OPFS write of a remote page commit with every write applied once",
    async (fault) => {
      const storageId = `page-fault-${fault}-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
      const writes = { before: OFFLINE_BEFORE, after: OFFLINE_AFTER };
      const faulted = await pageFaultPhase<FaultResult>({
        fault,
        phase: "fault",
        storageId,
        writes,
      });
      const recovered = await pageFaultPhase<PageRecoverResult>({
        fault,
        phase: "recover",
        storageId,
        writes,
      });

      expect(faulted.write).toBeDefined();
      if (fault === "short")
        expect(faulted.write?.stored).toBeLessThan(faulted.write?.requested ?? 0);
      else expect(faulted.write?.stored).toBe(faulted.write?.requested);
      expect(faulted.before).toHaveLength(OFFLINE_BEFORE);
      expect(recovered.after).toEqual(
        [
          ...faulted.before,
          ...Array.from({ length: OFFLINE_AFTER }, (_, index) => `after-${index}`),
        ].sort(),
      );
      expect(new Set(faulted.pushes).size).toBe(OFFLINE_BEFORE);
      expect(faulted.pushes).toHaveLength(OFFLINE_BEFORE);
      expect(new Set(recovered.pushes).size).toBe(OFFLINE_AFTER);
      expect(recovered.pushes).toHaveLength(OFFLINE_AFTER);
      expect(recovered.pushes.filter((id) => faulted.pushes.includes(id))).toEqual([]);
      const page = recovered.wire.indexOf("page");
      expect(page, JSON.stringify(recovered.wire)).toBeGreaterThanOrEqual(0);
      const beforePage = recovered.wire.slice(0, page);
      const evidence = JSON.stringify({ faulted, wire: recovered.wire });
      // Short or overreported, the write failed, so the engine cut the page's frame from its log
      // and the page never committed: the reopened driver fences replay until it repulls. (A
      // page that committed resolves as applied: remote's driver::write
      // a_reopened_driver_accepts_the_exact_committed_page_receipt.)
      expect(faulted.pullError?.message, evidence).toContain("EMBEDDED_COMMIT_INDETERMINATE");
      expect(faulted.runError, evidence).toContain("EMBEDDED_COMMIT_INDETERMINATE");
      expect(beforePage, evidence).toEqual([]);
    },
    60_000,
  );

  test("ends the remote actor on a malformed settlement with its typed error on pull and run", async () => {
    const storageId = `malformed-settlement-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const ended = await pageFaultPhase<MalformedResult>({
      fault: "short",
      phase: "malformed",
      storageId,
      writes: { before: 0, after: 0 },
    });
    const typed =
      "[convex-embedded:EMBEDDED_REPLICATION] remote actor exited: Convex protocol error: remote push settlement mutation ID does not match its queued envelope";
    expect(ended).toEqual({ pullError: typed, runError: typed });
  }, 30_000);

  // A reset closes the resident actor while its socket is still delivering; the close waits for
  // the deployment's answer to its progress report. Were the answer dropped for want of a
  // resident, the reconnect would stall until the operation deadline; the worker makes that
  // deadline unreachable, so the answer arriving is the only way the close ends.
  test("routes the frames that answer a closing remote actor to that actor", async () => {
    const storageId = `closing-actor-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const closed = await pageFaultPhase<ClosingResult>({
      fault: "short",
      phase: "closing",
      storageId,
      writes: { before: 0, after: 0 },
    });
    expect(closed.wire.filter((event) => event === "progress")).toEqual(["progress"]);
    expect(closed.held).toBeGreaterThan(0);
  }, 30_000);

  // The same answers, for a store closed with its remote actor still running: the store stays
  // reachable until the actor's close ends, so the answers reach it there too.
  test("routes the frames that answer a closing store's remote actor to that actor", async () => {
    const storageId = `closing-store-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const closed = await pageFaultPhase<ClosingResult>({
      fault: "short",
      phase: "storeClosing",
      storageId,
      writes: { before: 0, after: 0 },
    });
    expect(closed.wire.filter((event) => event === "progress")).toEqual(["progress"]);
    expect(closed.held).toBeGreaterThan(0);
  }, 30_000);

  // An author call queued behind a checkpoint waits for one step of it: the engine freezes the
  // due log and folds it, then merges what the fold calls for, in steps of at most
  // `WAL_WRITE_STEP_FRAMES` frames of work, while authors commit to the next log. The gate is
  // counted work on the `store.checkpoint` spans, never wall time, over two checkpoints of a
  // growing store: no step passes its bound, and authors land between the steps of one.
  test("bounds the checkpoint work an author call can wait behind", async () => {
    useIsolatedBrowserStorage("checkpoint-steps");
    const { ConvexEmbeddedClient } = await withTimeout(
      import("@estifanos-sh/convex-embedded/browser"),
      "browser package import",
    );
    const client = await openClient(new ConvexEmbeddedClient());
    const steps: Array<{ frames: number; remaining: number }> = [];
    const order: string[] = [];
    const stop = client.trace.subscribe((span) => {
      if (span.end === undefined) return;
      if (span.name === "store.checkpoint") {
        const { frames, remaining } = span.attributes;
        if (typeof frames !== "number" || typeof remaining !== "number") return;
        steps.push({ frames, remaining });
        order.push(remaining > 0 ? "step" : "done");
      } else if (Trace.commit(span)?.source === "local") {
        order.push("commit");
      }
    });
    try {
      const body = "x".repeat(32 * 1024);
      const latencies: number[] = [];
      const checkpoints = () => order.filter((entry) => entry === "done").length;
      for (let index = 0; index < 1_200 && checkpoints() < 2; index += 1) {
        const started = performance.now();
        await client.mutation(createDocument, {
          slug: `checkpoint-${index}`,
          title: `${index} ${body}`,
          updatedAt: index,
        });
        latencies.push(Math.round(performance.now() - started));
      }
      await waitForWithin(() => expect(checkpoints()).toBeGreaterThanOrEqual(2), 30_000);
      const sorted = [...latencies].sort((left, right) => left - right);
      console.info(
        "checkpoint steps",
        JSON.stringify({
          authors: latencies.length,
          p50: sorted[Math.floor(sorted.length / 2)],
          p99: sorted[Math.floor(sorted.length * 0.99)],
          max: sorted.at(-1),
          steps,
        }),
      );
      const backfilled = steps.reduce((sum, step) => sum + step.frames, 0);
      expect(backfilled, "the checkpoints drained the log past its bound").toBeGreaterThanOrEqual(
        2 * 2_048,
      );
      expect(
        Math.max(...steps.map((step) => step.frames)),
        "the most frames one checkpoint job folded",
      ).toBeLessThanOrEqual(256);
      const first = order.indexOf("step");
      expect(
        order.slice(first, order.indexOf("done")),
        "author commits land between the steps of one checkpoint",
      ).toContain("commit");
    } finally {
      stop();
    }
  }, 120_000);

  test("folds the OPFS commit log on wal.write", async () => {
    const storageId = `wal-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const worker = new Worker(new URL("./wal.ts", import.meta.url), { type: "module" });
    try {
      const message = await withTimeout(
        new Promise<WalMessage>((resolve, reject) => {
          worker.onmessage = (event: MessageEvent<WalMessage>) => resolve(event.data);
          worker.onerror = (event) => reject(new Error(event.message || "wal worker error"));
          worker.postMessage({ storageId });
        }),
        "wal worker run",
      );
      if (!message.ok) throw new Error(message.error);
      const result = message.result;
      expect(result.logBefore).toBeGreaterThan(0);
      expect(result.logAfter).toBeLessThan(result.logBefore);
      expect(result.rowsBefore).toBe(200);
      expect(result.rowsAfterReopen).toBe(200);
    } finally {
      worker.terminate();
    }
  }, 45_000);

  test("keeps every fenced write when its OPFS worker is terminated mid-write", async () => {
    for (let round = 0; round < 8; round += 1) {
      const storageId = `crash-${getTimerTime()}-${round}-${Math.random().toString(36).slice(2)}`;
      const writer = new Worker(new URL("./crash.ts", import.meta.url), { type: "module" });
      let acknowledged = 0;
      writer.onmessage = (event: MessageEvent<{ acknowledged: number }>) => {
        acknowledged = Math.max(acknowledged, event.data.acknowledged);
      };
      writer.postMessage({ storageId, mode: "write" });
      await vi.waitFor(() => expect(acknowledged).toBeGreaterThan(round), { timeout: 20_000 });
      await new Promise((resolve) => setTimeout(resolve, (round * 53) % 40));
      writer.terminate();
      const verifier = new Worker(new URL("./crash.ts", import.meta.url), { type: "module" });
      try {
        const message = await withTimeout(
          new Promise<CrashMessage>((resolve, reject) => {
            verifier.onmessage = (event: MessageEvent<CrashMessage>) => resolve(event.data);
            verifier.onerror = (event) => reject(new Error(event.message || "crash worker error"));
            verifier.postMessage({ storageId, mode: "verify" });
          }),
          "crash verify run",
        );
        if (!message.ok) throw new Error(message.error);
        expect(message.result.rows).toBeGreaterThanOrEqual(acknowledged);
        expect(message.result.rowsAfterWrite).toBe(message.result.rows + 1);
      } finally {
        verifier.terminate();
      }
    }
  }, 240_000);

  hosted(
    "converges alternating merge edits across independent browser stores and reopen",
    async () => {
      const remoteUrl = hostedRemoteUrl();
      const runId = `browser-merge-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
      const storageIds = [`${runId}-a`, `${runId}-b`];
      const { ConvexEmbeddedClient } = await withTimeout(
        import("@estifanos-sh/convex-embedded/browser"),
        "browser package import",
      );
      const open = async (storageId: string) => {
        localStorage.setItem("convex-embedded.storageId", storageId);
        return (await openClient(new ConvexEmbeddedClient({ url: remoteUrl }))) as DocumentClient;
      };
      let first = await open(storageIds[0]!);
      let second = await open(storageIds[1]!);
      let firstId: string | undefined;
      let secondId: string | undefined;
      const firstRemoteEvents: RemoteRecord[] = [];
      const secondRemoteEvents: RemoteRecord[] = [];
      const observeRemoteEvents = (client: DocumentClient, events: RemoteRecord[]) => {
        remote(client, events);
      };
      const watchDocuments = (client: DocumentClient) =>
        client.watch(listDocuments, { prefix: runId }).onUpdate(() => undefined);
      observeRemoteEvents(first, firstRemoteEvents);
      observeRemoteEvents(second, secondRemoteEvents);
      // Scoped to this run's slug, which both reads below already filter to. Unscoped,
      // `documents:read` returns the newest 40 rows of a deployment every browser run adds to, and a
      // fresh replica's first page costs one hosted round trip per merge field per row before it can
      // report anything — 12.9s against the workspace deployment on 2026-09-03, measured from a node
      // replica, against the 15s budget each wait below gets.
      const watches = [first, second].map(watchDocuments);
      const read = async (client: DocumentClient) =>
        (await client.query(listDocuments, { prefix: runId })).find((row) => row.slug === runId);
      const waitForTitle = async (client: DocumentClient, title: string) => {
        await waitForWithin(async () => expect((await read(client))?.title).toBe(title), 15_000);
      };

      try {
        const created = await first.mutation(createDocument, {
          slug: runId,
          title: "abc",
          updatedAt: readTime(),
        });
        firstId = created._id;
        await waitForTitle(second, "abc");
        secondId = (await read(second))!._id;
        watches.push(
          first.watch(getDocument, { id: created._id }).onUpdate(() => undefined),
          second.watch(getDocument, { id: secondId }).onUpdate(() => undefined),
        );

        await first.mutation(spliceDocumentTitle, {
          id: created._id,
          splices: [{ index: 3, delete: 0, insert: "A" }],
        });
        await waitForTitle(second, "abcA");

        await second.mutation(spliceDocumentTitle, {
          id: secondId,
          splices: [{ index: 4, delete: 0, insert: "B" }],
        });
        await Promise.all([waitForTitle(first, "abcAB"), waitForTitle(second, "abcAB")]);
        expect((await read(first))?._id).toBe(created._id);
        let burstTitle = "abcAB";
        for (let index = 0; index < 8; index += 1) {
          await first.mutation(spliceDocumentTitle, {
            id: created._id,
            splices: [{ index: burstTitle.length, delete: 0, insert: String(index) }],
          });
          burstTitle += String(index);
        }
        await Promise.all([waitForTitle(first, burstTitle), waitForTitle(second, burstTitle)]);
        await waitForWithin(async () => {
          await expect(
            browserCommands().embeddedRemoteDocumentMatches(remoteUrl, runId, burstTitle),
          ).resolves.toBe(true);
        }, 15_000);
        const accepted = (events: RemoteRecord[]) =>
          events.reduce((total, event) => total + (event.tick?.pushAccepted ?? 0), 0);
        const rebases = (events: RemoteRecord[]) =>
          events.reduce((total, event) => total + (event.tick?.pushRebases ?? 0), 0);
        await waitForWithin(async () => {
          // Nine merge edits originate on the first client (A plus the eight-edit
          // burst) and one originates on the second (B). Creation is proved by
          // the peer import above and by the close/reopen/delete lifecycle below.
          expect(accepted(firstRemoteEvents)).toBeGreaterThanOrEqual(9);
          expect(accepted(secondRemoteEvents)).toBeGreaterThanOrEqual(1);
        }, 15_000);
        expect(
          rebases(firstRemoteEvents) + rebases(secondRemoteEvents),
          JSON.stringify({ firstRemoteEvents, secondRemoteEvents }),
        ).toBe(0);

        watches.splice(0).forEach((stop) => stop());
        await Promise.all([first.close(), second.close()]);
        clients.delete(first);
        clients.delete(second);
        first = await open(storageIds[0]!);
        second = await open(storageIds[1]!);
        // The reopened clients are different instances, so the subscriptions above stop feeding the
        // arrays this test's failure dump reads. Without these the delete stage below has no
        // diagnostic at all.
        observeRemoteEvents(first, firstRemoteEvents);
        observeRemoteEvents(second, secondRemoteEvents);
        watches.push(...[first, second].map(watchDocuments));
        await Promise.all([waitForTitle(first, burstTitle), waitForTitle(second, burstTitle)]);

        const reopened = await read(first);
        if (!reopened) throw new Error("Reopened merge document was not readable before deletion.");
        await first.mutation(removeDocument, { id: reopened._id });
        await waitForWithin(async () => {
          await expect(read(first)).resolves.toBeUndefined();
          await expect(read(second)).resolves.toBeUndefined();
          await expect(
            browserCommands().embeddedRemoteDocumentExists(remoteUrl, runId),
          ).resolves.toBe(false);
        }, 15_000);
      } catch (error) {
        throw new Error(
          `hosted merge convergence failed: ${JSON.stringify({
            cause: error instanceof Error ? error.message : String(error),
            first: await read(first),
            firstRemoteEvents,
            firstStorage: await idMappings(first, firstId),
            second: await read(second),
            secondRemoteEvents,
            secondStorage: await idMappings(second, secondId),
          })}`,
        );
      } finally {
        watches.forEach((stop) => stop());
      }
    },
    60_000,
  );

  test("delivers an existing watch result to late watch-only browser pages", async () => {
    const channel = `watch-only-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(
      browserCommands().embeddedWatchOnlyLateSubscriber(channel),
      "watch-only late subscriber",
      // Each step is bounded on its own (harness `within`), so a hang names its step; the
      // scenario's bound only has to outlast a slow machine.
      180_000,
    );
  }, 240_000);

  test("survives multi-page browser churn without losing observed data", async () => {
    const channel = `stress-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(
      browserCommands().embeddedMultiPageStress(channel),
      "multi-page embedded runtime stress",
      // Each step is bounded on its own (harness `within`), so a hang names its step; the
      // scenario's bound only has to outlast a slow machine.
      180_000,
    );
  }, 240_000);
});

function hostedRemoteUrl(): string {
  const url = __CONVEX_EMBEDDED_HOSTED_URL__?.trim();
  if (!url) {
    throw new Error(
      "Set VITE_CONVEX_URL to an HTTPS Convex deployment before running hosted browser tests.",
    );
  }
  return url;
}

type BootMessage<T> = { error: string; ok: false } | { ok: true; result: T };

const OFFLINE_BEFORE = 4;
const OFFLINE_AFTER = 3;
const UNCLEAN_ROUNDS = 8;
const UNCLEAN_WOUND_ROWS = 40;
const UNCLEAN_REOPEN_BUDGET_MS = 8_000;
function spawnBootWorker(): Worker {
  return new Worker(new URL("./boot.ts", import.meta.url), { type: "module" });
}

function bootRequest<T>(worker: Worker, message: unknown, label: string): Promise<T> {
  return withTimeout(
    new Promise<T>((resolve, reject) => {
      worker.onmessage = (event: MessageEvent<BootMessage<T>>) => {
        if (event.data.ok) resolve(event.data.result);
        else reject(new Error(event.data.error));
      };
      worker.onerror = (event) => reject(new Error(event.message || `${label} worker error`));
      worker.postMessage(message);
    }),
    label,
  );
}

async function seedStore(storageId: string, rows: number): Promise<void> {
  const worker = spawnBootWorker();
  try {
    await bootRequest<{ rows: number }>(worker, { op: "seed", rows, storageId }, "boot seed");
  } finally {
    worker.terminate();
  }
}

async function bootStore(
  storageId: string,
  options: {
    documents?: boolean;
    recover?: { mutationId: string; index: number };
    storageWaitNoticeMs?: number;
  } = {},
): Promise<BootResult> {
  const worker = spawnBootWorker();
  try {
    return await bootRequest<BootResult>(
      worker,
      { op: "boot", storageId, ...options },
      "boot open",
    );
  } finally {
    worker.terminate();
  }
}

describe("browser boot stress", () => {
  test.each(["short", "overreported"] as const)(
    "refuses a %s OPFS log write and recovers one atomic outcome",
    async (fault) => {
      const rows = 5;
      const storageId = `write-fault-${fault}-${getTimerTime()}`;
      const worker = spawnBootWorker();
      let result: WriteFaultResult;
      try {
        result = await bootRequest(
          worker,
          { op: "writeFault", fault, rows, storageId },
          `OPFS log ${fault} write`,
        );
      } finally {
        worker.terminate();
      }
      expect(result.writes).toHaveLength(1);
      if (fault === "short") {
        expect(result.writes[0]?.stored).toBeLessThan(result.writes[0]?.requested ?? 0);
      } else {
        expect(result.writes[0]?.stored).toBe(result.writes[0]?.requested);
        expect(result.writes[0]?.reported).toBeGreaterThan(result.writes[0]?.requested ?? 0);
      }
      expect(result.accepted).toEqual([result.mutationId]);
      expect(result.acknowledged).toBe(false);
      expect(result.error).toBeDefined();
      const reopened = await bootStore(storageId, {
        documents: true,
        recover: { mutationId: result.mutationId, index: rows },
      });
      const recovery = reopened.recovery;
      expect(recovery).toBeDefined();
      if (recovery === undefined) throw new Error("fault recovery was not exercised");
      if (recovery.record.status === "committed") {
        const committed = recovery.record.result ?? null;
        expect(reopened.rows).toBe(rows + 1);
        expect(reopened.documents).toHaveLength(rows + 1);
        expect(reopened.documents).toEqual(expect.arrayContaining([...result.baseline, committed]));
        expect(recovery.record.commitSeq).toBeDefined();
        expect(recovery.result).toEqual(committed);
      } else {
        expect(recovery.record.status).toBe("accepted");
        expect(reopened.rows).toBe(rows);
        expect(reopened.documents).toEqual(result.baseline);
      }
      expect(recovery.terminal.status).toBe("committed");
      expect(recovery.terminal.mutationId).toBe(result.mutationId);
      expect(recovery.terminal.result ?? null).toEqual(recovery.result);
      expect(recovery.replay).toEqual(recovery.result);
      expect(recovery.documents).toHaveLength(rows + 1);
      expect(recovery.documents).toEqual(
        expect.arrayContaining([...result.baseline, recovery.result]),
      );
      await seedStore(storageId, 1);
      expect((await bootStore(storageId)).rows).toBe(rows + 2);
    },
    60_000,
  );

  test("reopens after unclean worker termination every round", async () => {
    const storageId = `boot-unclean-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(seedStore(storageId, 200), "seed unclean store");

    const reopenMs: number[] = [];
    const failures: string[] = [];
    for (let round = 0; round < UNCLEAN_ROUNDS; round += 1) {
      const wounded = spawnBootWorker();
      try {
        await bootRequest<{ wounded: true }>(
          wounded,
          { op: "wound", rows: UNCLEAN_WOUND_ROWS, storageId },
          "boot wound",
        );
      } finally {
        wounded.terminate();
      }

      const startedAt = getTimerTime();
      try {
        const reopened = await bootStore(storageId);
        const elapsed = getTimerTime() - startedAt;
        reopenMs.push(elapsed);
        expect(reopened.rows).toBeGreaterThanOrEqual(200);
        if (elapsed >= UNCLEAN_REOPEN_BUDGET_MS) {
          failures.push(`round ${round} reopen took ${Math.round(elapsed)}ms`);
        }
      } catch (error) {
        failures.push(
          `round ${round} reopen failed: ${error instanceof Error ? error.message : String(error)}`,
        );
      }
    }

    await mark("boot unclean termination timing", { failures, reopenMs, rounds: UNCLEAN_ROUNDS });
    expect(failures).toEqual([]);
    expect(reopenMs).toHaveLength(UNCLEAN_ROUNDS);
  }, 180_000);

  test("preserves data when the OPFS owner dies during open, commit, wal write, and close", async () => {
    const storageId = `boot-stage-death-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(seedStore(storageId, 120), "seed stage-death store");

    for (const stage of ["open", "commit", "wal", "close"] as const) {
      const wounded = spawnBootWorker();
      try {
        await bootRequest<{ stage: typeof stage; wounding: true }>(
          wounded,
          { op: "woundStage", stage, storageId },
          `boot ${stage} wound`,
        );
      } finally {
        wounded.terminate();
      }
      const reopened = await bootStore(storageId);
      expect(reopened.rows).toBeGreaterThanOrEqual(120);
    }
  }, 90_000);

  test("fails a corrupt store without replacing its bytes", async () => {
    const storageId = `boot-corrupt-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const worker = spawnBootWorker();
    let damaged: { bytes: number[] };
    try {
      damaged = await bootRequest(worker, { op: "damage", storageId }, "damage store");
    } finally {
      worker.terminate();
    }

    await expect(bootStore(storageId)).rejects.toThrow();

    const inspector = spawnBootWorker();
    try {
      const inspected = await bootRequest<{ bytes: number[] }>(
        inspector,
        { op: "inspect", storageId },
        "inspect corrupt store",
      );
      expect(inspected.bytes).toEqual(damaged.bytes);
    } finally {
      inspector.terminate();
    }
  }, 90_000);

  test("waits out a held predecessor OPFS handle instead of failing the boot", async () => {
    const storageId = `boot-held-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(seedStore(storageId, 100), "seed held store");

    const holder = spawnBootWorker();
    await bootRequest<{ held: true }>(holder, { op: "hold", storageId }, "boot hold");

    const releaseAfterMs = 600;
    const releasedAt = getTimerTime() + releaseAfterMs;
    let releaseAsked = false;
    const release = (async () => {
      await delay(releaseAfterMs);
      releaseAsked = true;
      await bootRequest<{ released: true }>(holder, { op: "release" }, "boot release");
    })();

    let reopened: BootResult | undefined;
    let bootError: unknown;
    const startedAt = getTimerTime();
    try {
      reopened = await bootStore(storageId);
    } catch (error) {
      bootError = error;
    }
    const reopenMs = getTimerTime() - startedAt;
    const askedBeforeBoot = releaseAsked;
    await release;
    holder.terminate();

    await mark("boot held predecessor timing", {
      bootError: bootError instanceof Error ? bootError.message : bootError,
      releaseAfterMs,
      reopenMs,
      waitedPastRelease: getTimerTime() >= releasedAt,
    });
    if (bootError) throw bootError;
    expect(reopened?.rows).toBe(100);
    // The boot answers only once the holder was asked to let the handle go, however long it took.
    expect(askedBeforeBoot).toBe(true);
    expect(reopened?.open?.events).toContainEqual(
      expect.objectContaining({
        name: "degraded",
        attributes: expect.objectContaining({ kind: "opfs-acquire-reclaimed" }),
      }),
    );
  }, 90_000);

  test("emits an ordered boot lifecycle ending at ready", async () => {
    const storageId = `boot-lifecycle-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(seedStore(storageId, 60), "seed lifecycle store");
    const booted = await bootStore(storageId);

    const events = booted.open?.events ?? [];
    const phases = events.filter((event) => event.name !== "degraded").map((event) => event.name);
    await mark("boot lifecycle events", { phases, total: events.length });

    expect(phases[0]).toBe("opfs-cell");
    expect(phases.at(-1)).toBe("ready");
    // Setup is a resumable candidate phase: it runs once the store is open, and may be attempted
    // more than once in a boot. Pin the order phases first appear, not their multiplicity.
    expect([...new Set(phases)]).toEqual([
      "opfs-cell",
      "wasm-load",
      "store-open",
      "store-setup",
      "ready",
    ]);
    expect(booted.open?.end).toBeDefined();
    expect(booted.rows).toBe(60);
  }, 90_000);

  test("emits a slow-open degradation past the storage wait notice threshold", async () => {
    const storageId = `boot-slow-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    await withTimeout(seedStore(storageId, 600), "seed slow-open store");
    const booted = await bootStore(storageId, { storageWaitNoticeMs: 1 });

    const events = booted.open?.events ?? [];
    const slow = events.find(
      (event) => event.name === "degraded" && event.attributes?.kind === "slow-open",
    );
    await mark("boot slow-open notice", { slowOpen: slow ?? null, total: events.length });
    expect(slow).toBeDefined();
    expect(slow?.attributes).toHaveProperty("waited_ms");
    expect(events.some((event) => event.name === "ready")).toBe(true);
    expect(booted.rows).toBe(600);
  }, 90_000);
});

interface RecoverResult {
  rebuilt: boolean;
  degraded: boolean;
  ready: boolean;
  dead: boolean;
  rowsBefore: number;
  rowsAfter: number;
}

type RecoverMessage = { error: string; ok: false } | { ok: true; result: RecoverResult };

describe("browser store-instance recovery", () => {
  // A genuinely wedged WASM instance cannot be reclaimed by reopening another WASM instance in
  // the same worker: the unresolved promise may retain the old linear memory forever. The safe
  // boundary is terminal worker disposal; the page/coordinator can then create a fresh worker.
  test("fails terminally after the pthread pool is killed", async () => {
    const storageId = `recover-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
    const worker = new Worker(new URL("./recovery.ts", import.meta.url), { type: "module" });
    try {
      const message = await withTimeout(
        new Promise<RecoverMessage>((resolve, reject) => {
          worker.onmessage = (event: MessageEvent<RecoverMessage>) => resolve(event.data);
          worker.onerror = (event) => reject(new Error(event.message || "recovery worker error"));
          worker.postMessage({ op: "recover", rows: 5, storageId });
        }),
        "store-instance recovery worker run",
        60_000,
      );
      if (!message.ok) throw new Error(message.error);
      const result = message.result;
      // The watchdog detects the wedge and refuses to allocate a second WASM instance in the same
      // worker. The seeded rows were durable before the terminal boundary.
      expect(result.degraded).toBe(true);
      expect(result.rebuilt).toBe(false);
      expect(result.ready).toBe(false);
      expect(result.dead).toBe(true);
      expect(result.rowsBefore).toBe(5);
      expect(result.rowsAfter).toBe(0);
    } finally {
      worker.terminate();
    }
  }, 90_000);
});

function track<T extends RuntimeClient>(client: T): T {
  clients.add(client);
  return client;
}

async function openClient<T extends RuntimeClient>(client: T): Promise<T> {
  track(client);
  await client.open();
  return client;
}

function useIsolatedBrowserStorage(label: string): void {
  localStorage.setItem(
    "convex-embedded.storageId",
    `${label}-${getTimerTime()}-${Math.random().toString(36).slice(2)}`,
  );
}

async function waitFor(assertion: () => void | Promise<void>): Promise<void> {
  return waitForWithin(assertion, 5_000);
}

async function waitForWithin(
  assertion: () => void | Promise<void>,
  timeoutMs: number,
): Promise<void> {
  await vi.waitFor(assertion, { interval: 25, timeout: timeoutMs });
}

async function expectPrefixedDocuments(
  client: { query(name: typeof listDocuments, args: { limit?: number }): Promise<DocumentRow[]> },
  prefix: string,
  expected: string[],
): Promise<void> {
  const rows = await withTimeout(client.query(listDocuments, {}), "document query");
  expect(documentSuffixes(rows, prefix)).toEqual(expected);
}

function documentSuffixes(rows: DocumentRow[], prefix: string): string[] {
  return rows
    .filter((row) => row.title.startsWith(prefix))
    .map((row) => row.title.slice(prefix.length));
}

async function writeDocument(
  client: DocumentClient,
  title: string,
  label = "document write",
): Promise<DocumentRow> {
  const fields = documentFields(title);
  return await withTimeout(client.mutation(createDocument, fields), `${label} create`);
}

function documentFields(title: string): {
  slug: string;
  title: string;
  updatedAt: number;
} {
  const now = getTimerTime();
  const slugBase = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "")
    .slice(0, 48);
  return {
    slug: `${slugBase || "document"}-${now.toString(36)}`,
    title,
    updatedAt: now,
  };
}

interface RemoteTick {
  pushAccepted?: number;
  pushAttempted?: number;
  pushConflicts?: number;
  pushFailed?: number;
  pushRebases?: number;
  received?: number;
  rowsApplied?: number;
  sent?: number;
  storeJobs?: number;
}

async function withTimeout<T>(promise: Promise<T>, label: string, timeoutMs = 30_000): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new Error(`browser runtime timed out during ${label}`)),
          timeoutMs,
        );
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function mark(phase: string, detail?: unknown): Promise<void> {
  const entry = {
    detail,
    now: getTimerTime(),
    phase,
    runtime: performance.now(),
    url: (globalThis as { location?: { href: string } }).location?.href ?? "",
  };
  console.log(`[embedded browser runtime] ${phase}`);
  await Promise.race([
    fetch(`/__convex_embedded_browser_log?entry=${encodeURIComponent(JSON.stringify(entry))}`),
    delay(250),
  ]).catch(() => undefined);
}

function browserCommands(): {
  embeddedMultiPage(channel: string): Promise<void>;
  embeddedMultiPageStress(channel: string): Promise<void>;
  embeddedRemoteDocumentExists(url: string, slug: string): Promise<boolean>;
  embeddedRemoteDocumentMatches(url: string, slug: string, title: string): Promise<boolean>;
  embeddedWatchOnlyLateSubscriber(channel: string): Promise<void>;
} {
  return commands as unknown as {
    embeddedMultiPage(channel: string): Promise<void>;
    embeddedMultiPageStress(channel: string): Promise<void>;
    embeddedRemoteDocumentExists(url: string, slug: string): Promise<boolean>;
    embeddedRemoteDocumentMatches(url: string, slug: string, title: string): Promise<boolean>;
    embeddedWatchOnlyLateSubscriber(channel: string): Promise<void>;
  };
}

async function pageFaultPhase<T>(request: PageFaultRequest): Promise<T> {
  const worker = new Worker(new URL("./pagefault.ts", import.meta.url), { type: "module" });
  try {
    const message = await withTimeout(
      new Promise<{ ok: true; result: T } | { ok: false; error: string }>((resolve, reject) => {
        worker.onmessage = (event) => resolve(event.data);
        worker.onerror = (event) => reject(new Error(event.message || "page fault worker error"));
        worker.postMessage(request);
      }),
      `page fault ${request.phase}`,
    );
    if (!message.ok) throw new Error(message.error);
    return message.result;
  } finally {
    worker.terminate();
  }
}

interface CloneClient {
  mutation(
    reference: typeof createDocument,
    args: { slug: string; title: string },
  ): Promise<DocumentRow>;
  watch(
    reference: unknown,
    args: Record<string, unknown>,
  ): {
    localQueryResult(): unknown;
    onUpdate(onUpdate: () => void, onError?: (error: unknown) => void): () => void;
  };
}

/** Every own key at every depth, as `path:key`, sorted: what a clone must carry across. */
function ownKeys(value: unknown, path = ""): string[] {
  if (typeof value !== "object" || value === null) return [];
  return Reflect.ownKeys(value)
    .flatMap((key) => {
      const name = String(key);
      return [`${path}:${name}`, ...ownKeys(Reflect.get(value, key), `${path}/${name}`)];
    })
    .sort();
}

/** The paths of every frozen object in `value`. */
function frozenPaths(value: unknown, path = ""): string[] {
  if (typeof value !== "object" || value === null) return [];
  return [
    ...(Object.isFrozen(value) ? [path || "/"] : []),
    ...Reflect.ownKeys(value).flatMap((key) =>
      frozenPaths(Reflect.get(value, key), `${path}/${String(key)}`),
    ),
  ];
}

async function cloneClient(label: string) {
  useIsolatedBrowserStorage(label);
  const { ConvexEmbeddedClient } = await withTimeout(
    import("@estifanos-sh/convex-embedded/browser"),
    "browser package import",
  );
  const convex = (await openClient(new ConvexEmbeddedClient())) as unknown as CloneClient;
  const created = await withTimeout(
    convex.mutation(createDocument, { slug: `${label}-${getTimerTime()}`, title: "first" }),
    "create document",
  );
  await withTimeout(
    convex.mutation(createDocument, { slug: `${label}-b-${getTimerTime()}`, title: "second" }),
    "create second document",
  );
  return { convex, created };
}

/** The first non-empty result a watch delivers, or its error. */
async function watched(
  convex: CloneClient,
  name: string,
  reference: unknown,
  args: Record<string, unknown>,
): Promise<unknown> {
  const watch = convex.watch(reference, args);
  const ready = () => {
    const value = watch.localQueryResult();
    return value !== undefined && value !== null && (!Array.isArray(value) || value.length > 0);
  };
  await withTimeout(
    new Promise<void>((resolve, reject) => {
      if (ready()) return resolve();
      const stop = watch.onUpdate(
        () => {
          if (!ready()) return;
          stop();
          resolve();
        },
        (error) => {
          stop();
          reject(error instanceof Error ? error : new Error(String(error)));
        },
      );
    }),
    `watch ${name}`,
  );
  return watch.localQueryResult();
}

/** A real dedicated worker that posts back whatever it receives. */
class Echo {
  readonly #worker = new Worker(
    URL.createObjectURL(
      new Blob(["onmessage = (event) => postMessage(event.data);"], { type: "text/javascript" }),
    ),
  );

  /**
   * Send `value` there and back: no `DataCloneError`, the same value and own keys at every depth,
   * the sender's frozenness untouched, and a clone that arrives unfrozen, for its receiver to own.
   */
  async check(shape: string, value: unknown): Promise<void> {
    const frozen = frozenPaths(value);
    const arrived = await withTimeout(
      new Promise<unknown>((resolve, reject) => {
        this.#worker.onmessage = (event: MessageEvent) => resolve(event.data);
        this.#worker.onerror = (event) => reject(new Error(event.message));
        try {
          this.#worker.postMessage(value);
        } catch (error) {
          reject(new Error(`${shape}: ${error instanceof Error ? error.name : "error"}`));
        }
      }),
      `postMessage ${shape}`,
    );
    expect(arrived, shape).toEqual(value);
    expect(ownKeys(arrived), shape).toEqual(ownKeys(value));
    expect(frozenPaths(value), shape).toEqual(frozen);
    expect(frozenPaths(arrived), shape).toEqual([]);
  }

  async [Symbol.asyncDispose](): Promise<void> {
    this.#worker.terminate();
  }
}
