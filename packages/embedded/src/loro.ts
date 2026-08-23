/** Application-authorized structural Loro document handles. */
import { getFunctionName, type FunctionReference } from "convex/server";
import type { Value } from "convex/values";
import type { LoroDoc } from "loro-crdt";

import type { EmbeddedClient, Watch } from "./client";
import type { LoroFieldCapability } from "./loro/capability";

export { loroField, type LoroFieldCapability } from "./loro/capability";

/** Live local-durability state for a structural document handle. */
export type LoroDocumentStatus =
  | { readonly state: "ready" }
  | { readonly state: "dirty" }
  | { readonly state: "rebind" }
  | { readonly state: "error"; readonly error: Error }
  | { readonly state: "closed" };

/** Options for opening one application-authorized structural field. */
export interface LoroDocumentOptions<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
> {
  /** Query that authorizes access and returns `loroField(...)`; its projection keeps the watch live. */
  capability: FunctionReference<"query", "public", Args, LoroFieldCapability<Projection>>;
  /** Mutation that authorizes the write and forwards the authored update and current projection. */
  apply: FunctionReference<
    "mutation",
    "public",
    Args & { update: ArrayBuffer; projection: Projection },
    MutationResult
  >;
  args: Args;
  /** Construct documents from the same Loro runtime instance used by the editor binding. */
  create: () => LoroDoc;
}

/** A real application-owned LoroDoc plus explicit local durability fences. */
export interface LoroDocumentHandle<Projection> {
  /** Real `loro-crdt` document accepted by official Loro bindings. */
  readonly doc: LoroDoc;
  /** Latest deep materialized projection. */
  value(): Projection;
  /** Import and durably persist an externally supplied update. */
  apply(update: Uint8Array): Promise<void>;
  /** Resolve once every local update observed before this call is committed to local storage. */
  flush(): Promise<void>;
  /** Observe live dirty/error/closed transitions. */
  onStatus(listener: (status: LoroDocumentStatus) => void): () => void;
  /** Observe document identity replacement after an authoritative rejection rewinds local state. */
  onDocument(listener: (doc: LoroDoc) => void): () => void;
  /** Flush pending updates, detach the authorization watch, and close this handle. */
  close(): Promise<void>;
}

export async function openLoroDocument<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
>(
  client: EmbeddedClient,
  options: LoroDocumentOptions<Args, Projection, MutationResult>,
  snapshotRead: (table: string, rowId: string, field: string) => Promise<ArrayBuffer | undefined>,
): Promise<LoroDocumentHandle<Projection>> {
  const capability = (await client.query(
    options.capability as FunctionReference<"query">,
    options.args,
  )) as LoroFieldCapability<Projection>;
  assertCapability(capability);
  let doc = options.create();
  const initial = await snapshotRead(capability.table, capability.rowId, capability.field);
  if (initial !== undefined) doc.import(new Uint8Array(initial));
  else assertEmptyProjection(capability.projection);

  let closed = false;
  let status: LoroDocumentStatus = { state: "ready" };
  let queue = Promise.resolve();
  let firstWriteFailure: unknown;
  let pendingWrites = 0;
  let writeEpoch = 0;
  let repairAfterWriteFailure: () => void = () => undefined;
  const listeners = new Set<(status: LoroDocumentStatus) => void>();
  const documentListeners = new Set<(doc: LoroDoc) => void>();

  const publish = (next: LoroDocumentStatus) => {
    status = next;
    for (const listener of listeners) listener(status);
  };
  const write = (update: Uint8Array): Promise<void> => {
    if (closed) return Promise.reject(new Error("Loro document handle is closed."));
    writeEpoch += 1;
    pendingWrites += 1;
    const detached = update.buffer.slice(
      update.byteOffset,
      update.byteOffset + update.byteLength,
    ) as ArrayBuffer;
    const projection = doc.toJSON() as Projection;
    publish({ state: "dirty" });
    const task = queue.then(async () => {
      await client.mutation(options.apply as FunctionReference<"mutation">, {
        ...options.args,
        update: detached,
        projection,
      });
    });
    queue = task.then(
      () => {
        pendingWrites -= 1;
        if (!closed && pendingWrites === 0) publish({ state: "ready" });
      },
      (reason: unknown) => {
        pendingWrites -= 1;
        const error = reason instanceof Error ? reason : new Error(String(reason));
        firstWriteFailure ??= error;
        if (!closed) publish({ error, state: "error" });
        repairAfterWriteFailure();
      },
    );
    return task;
  };

  let unsubscribeUpdates = subscribeDocumentUpdates(doc, write);
  const watch: Watch<LoroFieldCapability<Projection>> = client.watchQuery(
    options.capability as FunctionReference<"query">,
    options.args,
  ) as Watch<LoroFieldCapability<Projection>>;
  let refreshTail = Promise.resolve();
  const replaceFromDurableSnapshot = async () => {
    publish({ state: "rebind" });
    // A settlement may race edits made immediately after the rejected edit. Wait until the local
    // durability queue is momentarily stable, then verify no new edit landed while reading.
    while (!closed) {
      const observedEpoch = writeEpoch;
      await queue;
      if (observedEpoch !== writeEpoch) continue;
      const snapshot = await snapshotRead(capability.table, capability.rowId, capability.field);
      if (observedEpoch !== writeEpoch) continue;
      if (snapshot === undefined) return;
      const replacement = options.create();
      replacement.import(new Uint8Array(snapshot));
      unsubscribeUpdates();
      doc = replacement;
      unsubscribeUpdates = subscribeDocumentUpdates(doc, write);
      for (const listener of documentListeners) listener(doc);
      if (pendingWrites === 0) publish({ state: "ready" });
      return;
    }
  };
  const enqueueDurableReplacement = () => {
    refreshTail = refreshTail.then(replaceFromDurableSnapshot).catch((reason: unknown) => {
      const error = reason instanceof Error ? reason : new Error(String(reason));
      if (!closed) publish({ error, state: "error" });
    });
  };
  repairAfterWriteFailure = enqueueDurableReplacement;
  const unsubscribeWatch = watch.onUpdate(() => {
    refreshTail = refreshTail
      .then(async () => {
        if (closed) return;
        const next = watch.localQueryResult();
        if (next === undefined) return;
        assertSameCapability(capability, next);
        const snapshot = await snapshotRead(next.table, next.rowId, next.field);
        if (snapshot !== undefined) doc.import(new Uint8Array(snapshot));
      })
      .catch((reason: unknown) => {
        if (!closed) {
          const error = reason instanceof Error ? reason : new Error(String(reason));
          publish({ error, state: "error" });
        }
      });
  });
  const unsubscribeSettlements = client.subscribeToMutationSettlements((settlement) => {
    if (
      settlement.outcome === "applied" ||
      settlement.functionName !== getFunctionName(options.apply) ||
      closed
    ) {
      return;
    }
    enqueueDurableReplacement();
  });

  return {
    get doc() {
      return doc;
    },
    value: () => doc.toJSON() as Projection,
    apply: async (update) => {
      if (closed) throw new Error("Loro document handle is closed.");
      doc.import(update);
      await write(update);
    },
    flush: async () => {
      doc.commit();
      await Promise.resolve();
      await queue;
      if (firstWriteFailure !== undefined) {
        const reason = firstWriteFailure;
        firstWriteFailure = undefined;
        throw reason;
      }
    },
    onStatus: (listener) => {
      listeners.add(listener);
      listener(status);
      return () => listeners.delete(listener);
    },
    onDocument: (listener) => {
      documentListeners.add(listener);
      listener(doc);
      return () => documentListeners.delete(listener);
    },
    close: async () => {
      if (closed) return;
      doc.commit();
      await Promise.resolve();
      let failure: unknown;
      try {
        await queue;
        failure = firstWriteFailure;
        firstWriteFailure = undefined;
      } finally {
        closed = true;
        unsubscribeUpdates();
        unsubscribeWatch();
        unsubscribeSettlements();
        await refreshTail;
        publish({ state: "closed" });
        listeners.clear();
        documentListeners.clear();
      }
      if (failure !== undefined) throw failure;
    },
  };
}

function subscribeDocumentUpdates(
  doc: LoroDoc,
  write: (update: Uint8Array) => Promise<void>,
): () => void {
  return doc.subscribeLocalUpdates((update) => {
    void write(update).catch(() => undefined);
  });
}

function assertCapability(value: unknown): asserts value is LoroFieldCapability<unknown> {
  if (
    typeof value !== "object" ||
    value === null ||
    typeof (value as LoroFieldCapability<unknown>).table !== "string" ||
    typeof (value as LoroFieldCapability<unknown>).rowId !== "string" ||
    typeof (value as LoroFieldCapability<unknown>).field !== "string"
  ) {
    throw new Error("Authorized Loro query did not return a Loro field capability.");
  }
}

function assertSameCapability(
  initial: LoroFieldCapability<unknown>,
  next: LoroFieldCapability<unknown>,
): void {
  assertCapability(next);
  if (
    initial.table !== next.table ||
    initial.rowId !== next.rowId ||
    initial.field !== next.field
  ) {
    throw new Error(
      "Authorized Loro capability changed its field address while the handle was open.",
    );
  }
}

function assertEmptyProjection(projection: unknown): void {
  if (
    typeof projection !== "object" ||
    projection === null ||
    Array.isArray(projection) ||
    Object.keys(projection).length !== 0
  ) {
    throw new Error(
      "A first-touch e.loro field must have an empty-object projection; initialize structure through the LoroDoc so its causal history is durable.",
    );
  }
}
