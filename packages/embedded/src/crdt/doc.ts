import { getFunctionName, type FunctionReference } from "convex/server";
import { ConvexError, type Value } from "convex/values";

import type { EmbeddedClient, Watch } from "../runtime/client";
import { EmbeddedError } from "../lib/error";
import { isDocFieldCapability, type DocFieldCapability } from "./capability";

export { docField, type DocFieldCapability } from "./capability";

/**
 * What a collaborative document must do to be driven by a `DocHandle`.
 *
 * Structural rather than a named implementation: Embedded never constructs the
 * document — the application does, and hands the same instance to its editor
 * binding — so all this has to describe is the six operations the handle calls
 * on whatever it was given. `loro-crdt`'s `LoroDoc` satisfies it, which is why
 * the type used to name that package outright; nothing here requires it to.
 */
export interface CollaborativeDocument {
  import(bytes: Uint8Array): unknown;
  export(options: { readonly from: DocumentVersion; readonly mode: "update" }): Uint8Array;
  commit(): unknown;
  subscribeLocalUpdates(listener: (update: Uint8Array) => void): () => void;
  toJSON(): Record<string, unknown>;
  oplogVersion(): DocumentVersion;
}

/** A document's causal position, per peer. */
export interface DocumentVersion {
  toJSON(): Map<unknown, number>;
}

export interface DocRewindCause {
  readonly code?: string;
  readonly message: string;
}

export type DocStatus<Doc extends CollaborativeDocument = CollaborativeDocument> =
  | { readonly state: "ready" }
  | { readonly state: "dirty" }
  | {
      readonly state: "rebind";
      readonly cause: DocRewindCause;
      readonly discarded: Doc;
    }
  | { readonly state: "error"; readonly error: Error }
  | { readonly state: "closed" };

export interface DocOptions<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
  Doc extends CollaborativeDocument = CollaborativeDocument,
> {
  capability: FunctionReference<"query", "public", Args, DocFieldCapability<Projection>>;
  apply: FunctionReference<"mutation", "public", Args & { update: ArrayBuffer }, MutationResult>;
  args: Args;
  create: () => Doc;
}

export interface DocHandle<Projection, Doc extends CollaborativeDocument = CollaborativeDocument> {
  readonly doc: Doc;
  value(): Projection;
  flush(): Promise<void>;
  onStatus(listener: (status: DocStatus<Doc>) => void): () => void;
  onDocument(listener: (doc: Doc) => void): () => void;
  close(): Promise<void>;
}

export async function openDocument<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
  Doc extends CollaborativeDocument = CollaborativeDocument,
>(
  client: EmbeddedClient,
  options: DocOptions<Args, Projection, MutationResult, Doc>,
  snapshotRead: (table: string, rowId: string, field: string) => Promise<ArrayBuffer | undefined>,
): Promise<DocHandle<Projection, Doc>> {
  const capability = (await client.query(
    options.capability as FunctionReference<"query">,
    options.args,
  )) as DocFieldCapability<Projection>;
  assertCapability(capability);
  let doc = options.create();
  const initial = await snapshotRead(capability.table, capability.rowId, capability.field);
  if (initial !== undefined) doc.import(new Uint8Array(initial));
  else assertEmptyCapability(capability);

  let closed = false;
  let status: DocStatus<Doc> = { state: "ready" };
  let queue = Promise.resolve();
  let unreportedWriteFailure: unknown;
  let pendingWrites = 0;
  let writeEpoch = 0;
  let repairAfterWriteFailure: (cause: DocRewindCause) => void = () => undefined;
  let retryUnrepaired: () => void = () => undefined;
  const authoredMutations = new Set<string>();
  const listeners = new Set<(status: DocStatus<Doc>) => void>();
  const documentListeners = new Set<(doc: Doc) => void>();

  const publish = (next: DocStatus<Doc>) => {
    status = next;
    for (const listener of listeners) listener(status);
  };
  const applyUpdate = async (update: Uint8Array): Promise<void> => {
    await client.mutationAuthored(
      options.apply as FunctionReference<"mutation">,
      {
        ...options.args,
        update: update.buffer.slice(
          update.byteOffset,
          update.byteOffset + update.byteLength,
        ) as ArrayBuffer,
      },
      (mutationId) => authoredMutations.add(mutationId),
    );
  };
  const write = (update: Uint8Array): Promise<void> => {
    if (closed) return Promise.reject(new Error("Loro document handle is closed."));
    writeEpoch += 1;
    pendingWrites += 1;
    const detached = update.slice();
    publish({ state: "dirty" });
    const task = queue.then(async () => {
      await applyUpdate(detached);
    });
    queue = task.then(
      () => {
        pendingWrites -= 1;
        if (unrepaired !== undefined) retryUnrepaired();
        else if (!closed && pendingWrites === 0) publish({ state: "ready" });
      },
      (reason: unknown) => {
        pendingWrites -= 1;
        const error = reason instanceof Error ? reason : new Error(String(reason));
        unreportedWriteFailure ??= error;
        if (!closed) publish({ error, state: "error" });
        repairAfterWriteFailure(rewindCause(error));
      },
    );
    return task;
  };

  let unsubscribeUpdates = subscribeDocumentUpdates(doc, write);
  const watch: Watch<DocFieldCapability<Projection>> = client.watchQuery(
    options.capability as FunctionReference<"query">,
    options.args,
  ) as Watch<DocFieldCapability<Projection>>;
  let refreshTail = Promise.resolve();
  let unrepaired: DocRewindCause | undefined;
  const rewindTo = (replacement: Doc, cause: DocRewindCause) => {
    publish({ cause, discarded: doc, state: "rebind" });
    unsubscribeUpdates();
    doc = replacement;
    unsubscribeUpdates = subscribeDocumentUpdates(doc, write);
    for (const listener of documentListeners) listener(doc);
  };
  const repairFromDurableSnapshot = async (cause: DocRewindCause, retire: boolean) => {
    while (!closed) {
      const observedEpoch = writeEpoch;
      await queue;
      if (observedEpoch !== writeEpoch) continue;
      const snapshot = await snapshotRead(capability.table, capability.rowId, capability.field);
      if (observedEpoch !== writeEpoch) continue;
      if (snapshot === undefined) {
        throw new Error(
          `Durable Loro state for ${capability.table}.${capability.field} on ${capability.rowId} no longer exists, so this handle cannot rewind to it.`,
        );
      }
      const replacement = options.create();
      replacement.import(new Uint8Array(snapshot));
      if (!retire) {
        const missing = missingOperations(doc, replacement);
        if (missing === undefined) {
          unrepaired = undefined;
          if (!closed && pendingWrites === 0) publish({ state: "ready" });
          return;
        }
        if (observedEpoch !== writeEpoch) continue;
        try {
          await applyUpdate(missing);
          unrepaired = undefined;
          if (!closed && pendingWrites === 0) publish({ state: "ready" });
          return;
        } catch (reason: unknown) {
          const error = reason instanceof Error ? reason : new Error(String(reason));
          if (!isRefusal(reason)) {
            unrepaired = cause;
            if (!closed) publish({ error, state: "error" });
            return;
          }
          cause = rewindCause(error);
        }
      }
      unrepaired = undefined;
      rewindTo(replacement, cause);
      if (pendingWrites === 0) publish({ state: "ready" });
      return;
    }
  };
  const enqueueRepair = (cause: DocRewindCause, retire: boolean) => {
    refreshTail = refreshTail
      .then(async () => await repairFromDurableSnapshot(cause, retire))
      .catch((reason: unknown) => {
        unrepaired = cause;
        const error = reason instanceof Error ? reason : new Error(String(reason));
        if (!closed) publish({ error, state: "error" });
      });
  };
  repairAfterWriteFailure = (cause) => enqueueRepair(cause, false);
  retryUnrepaired = () => {
    if (unrepaired === undefined) return;
    const cause = unrepaired;
    unrepaired = undefined;
    enqueueRepair(cause, false);
  };
  const unsubscribeWatch = watch.onUpdate(() => {
    refreshTail = refreshTail
      .then(async () => {
        if (closed) return;
        const next = watch.localQueryResult();
        if (next === undefined) return;
        assertSameCapability(capability, next);
        const snapshot = await snapshotRead(next.table, next.rowId, next.field);
        if (snapshot !== undefined) doc.import(new Uint8Array(snapshot));
        if (unrepaired !== undefined) {
          const cause = unrepaired;
          unrepaired = undefined;
          try {
            await repairFromDurableSnapshot(cause, false);
          } catch (reason: unknown) {
            unrepaired = cause;
            throw reason;
          }
        }
      })
      .catch((reason: unknown) => {
        if (!closed) {
          const error = reason instanceof Error ? reason : new Error(String(reason));
          publish({ error, state: "error" });
        }
      });
  });
  const unsubscribeSettlements = client.subscribeToMutationSettlements((settlement) => {
    if (!authoredMutations.delete(settlement.mutationId)) return;
    if (
      settlement.outcome === "applied" ||
      settlement.functionName !== getFunctionName(options.apply) ||
      closed
    ) {
      return;
    }
    const error = new Error(
      `${settlement.functionName} was refused after it committed locally, so this document's authored edits were discarded.${retainedRevisionSuffix(settlement.retainedRevisions)}`,
    );
    unreportedWriteFailure ??= error;
    publish({ error, state: "error" });
    enqueueRepair({ code: settlement.code, message: truncateCause(error.message) }, true);
  });

  return {
    get doc() {
      return doc;
    },
    value: () => doc.toJSON() as Projection,
    flush: async () => {
      doc.commit();
      await Promise.resolve();
      await queue;
      if (unreportedWriteFailure !== undefined) {
        const reason = unreportedWriteFailure;
        unreportedWriteFailure = undefined;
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
      try {
        await queue;
      } finally {
        unsubscribeUpdates();
        unsubscribeWatch();
        unsubscribeSettlements();
        await refreshTail;
        closed = true;
        authoredMutations.clear();
        publish({ state: "closed" });
        listeners.clear();
        documentListeners.clear();
      }
    },
  };
}

function subscribeDocumentUpdates(
  doc: CollaborativeDocument,
  write: (update: Uint8Array) => Promise<void>,
): () => void {
  return doc.subscribeLocalUpdates((update) => {
    void write(update).catch(() => undefined);
  });
}

function truncateCause(message: string): string {
  return message.length > 512 ? message.slice(0, 512) : message;
}

function isRefusal(error: unknown): boolean {
  return error instanceof ConvexError;
}

function rewindCause(error: Error): DocRewindCause {
  const code =
    error instanceof EmbeddedError
      ? error.code
      : // A native boundary rebuilds the failure from its message alone, so a code that crossed
        /\[convex-embedded:([A-Z_]+)\]/.exec(error.message)?.[1];
  return { code, message: truncateCause(error.message) };
}

function missingOperations(
  session: CollaborativeDocument,
  durable: CollaborativeDocument,
): Uint8Array | undefined {
  const durableVersion = durable.oplogVersion();
  const covered = durableVersion.toJSON();
  let ahead = false;
  for (const [peer, counter] of session.oplogVersion().toJSON()) {
    if ((covered.get(peer) ?? 0) < counter) {
      ahead = true;
      break;
    }
  }
  return ahead ? session.export({ from: durableVersion, mode: "update" }) : undefined;
}

function retainedRevisionSuffix(
  revisions: readonly { readonly table: string; readonly id: string; readonly revId: string }[],
): string {
  if (revisions.length === 0) return "";
  const names = revisions
    .map((revision) => `${revision.table}/${revision.id}@${revision.revId}`)
    .join(", ");
  return ` The row state they replaced was retained as ${names}.`;
}

function assertCapability(value: unknown): asserts value is DocFieldCapability<unknown> {
  if (!isDocFieldCapability(value)) {
    throw new Error("Authorized Loro query did not return a Loro field capability.");
  }
}

function assertSameCapability(
  initial: DocFieldCapability<unknown>,
  next: DocFieldCapability<unknown>,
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

function assertEmptyCapability(capability: DocFieldCapability<unknown>): void {
  if (!capability.empty) {
    throw new Error(
      "A first-touch e.loro field must have an empty-object projection; initialize structure through the LoroDoc so its causal history is durable.",
    );
  }
}
