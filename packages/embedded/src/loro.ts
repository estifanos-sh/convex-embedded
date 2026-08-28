/** Application-authorized structural Loro document handles. */
import { getFunctionName, type FunctionReference } from "convex/server";
import { ConvexError, type Value } from "convex/values";
import type { LoroDoc } from "loro-crdt";

import type { EmbeddedClient, Watch } from "./client";
import { EmbeddedError } from "./lib/error";
import type { LoroFieldCapability } from "./loro/capability";

export { loroField, type LoroFieldCapability } from "./loro/capability";

/**
 * Why a handle rewound to durable state and replaced its document.
 *
 * @remarks
 * `code` is the code the refusal carried when it had one; `message` is that refusal's text.
 */
export interface LoroRewindCause {
  readonly code?: string;
  readonly message: string;
}

/** Live local-durability state for a structural document handle. */
export type LoroDocumentStatus<Doc extends LoroDoc = LoroDoc> =
  | { readonly state: "ready" }
  | { readonly state: "dirty" }
  /**
   * Edits `cause` names were refused and `doc` is being replaced.
   *
   * @remarks
   * `discarded` is the retiring session, still holding every operation the replacement lacks. It
   * is handed over before it is dropped so a refusal can be shown, exported, or re-authored; a
   * handle never destroys authored text without the application seeing it first.
   */
  | {
      readonly state: "rebind";
      readonly cause: LoroRewindCause;
      readonly discarded: Doc;
    }
  | { readonly state: "error"; readonly error: Error }
  | { readonly state: "closed" };

/** Options for opening one application-authorized structural field. */
export interface LoroDocumentOptions<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
  Doc extends LoroDoc = LoroDoc,
> {
  /** Query that authorizes access and returns `loroField(...)`; its digest keeps the watch live. */
  capability: FunctionReference<"query", "public", Args, LoroFieldCapability<Projection>>;
  /** Mutation that authorizes the write and forwards the authored update. */
  apply: FunctionReference<"mutation", "public", Args & { update: ArrayBuffer }, MutationResult>;
  args: Args;
  /**
   * Construct documents from the same Loro runtime instance used by the editor binding. Its
   * return type flows to {@link LoroDocumentHandle.doc}, so a binding-specific container shape
   * such as `loro-prosemirror`'s `LoroDocType` reaches the binding without a cast.
   *
   * @remarks
   * Every document this returns must be a fresh Loro session with its own peer — the default a
   * bare `new LoroDoc()` already has. Do not pin it to a peer another live document uses: two
   * sessions sharing a peer mint conflicting operations under one `(peer, counter)` and diverge
   * replicas permanently. `create` is called again for each rewind, so bindings that capture a
   * peer id — `CursorAwareness`, `UndoManager` — must re-attach from
   * {@link LoroDocumentHandle.onDocument}.
   */
  create: () => Doc;
}

/** A real application-owned LoroDoc plus explicit local durability fences. */
export interface LoroDocumentHandle<Projection, Doc extends LoroDoc = LoroDoc> {
  /** Real `loro-crdt` document accepted by official Loro bindings. */
  readonly doc: Doc;
  /** Latest deep materialized projection. */
  value(): Projection;
  /**
   * Resolve once every local update observed before this call is committed to local storage.
   *
   * @throws The first write failure not yet reported to a caller. A failure reaches `onStatus`
   * unconditionally and this call at most once; `close` never re-reports it.
   */
  flush(): Promise<void>;
  /** Observe live dirty/rebind/error/closed transitions. */
  onStatus(listener: (status: LoroDocumentStatus<Doc>) => void): () => void;
  /** Observe document identity replacement after an authoritative rejection rewinds local state. */
  onDocument(listener: (doc: Doc) => void): () => void;
  /** Flush pending updates, detach the authorization watch, and close this handle. */
  close(): Promise<void>;
}

export async function openLoroDocument<
  Args extends Record<string, Value>,
  Projection extends Value,
  MutationResult,
  Doc extends LoroDoc = LoroDoc,
>(
  client: EmbeddedClient,
  options: LoroDocumentOptions<Args, Projection, MutationResult, Doc>,
  snapshotRead: (table: string, rowId: string, field: string) => Promise<ArrayBuffer | undefined>,
): Promise<LoroDocumentHandle<Projection, Doc>> {
  const capability = (await client.query(
    options.capability as FunctionReference<"query">,
    options.args,
  )) as LoroFieldCapability<Projection>;
  assertCapability(capability);
  let doc = options.create();
  const initial = await snapshotRead(capability.table, capability.rowId, capability.field);
  if (initial !== undefined) doc.import(new Uint8Array(initial));
  else assertEmptyCapability(capability);

  let closed = false;
  let status: LoroDocumentStatus<Doc> = { state: "ready" };
  let queue = Promise.resolve();
  let unreportedWriteFailure: unknown;
  let pendingWrites = 0;
  let writeEpoch = 0;
  let repairAfterWriteFailure: (cause: LoroRewindCause) => void = () => undefined;
  let retryUnrepaired: () => void = () => undefined;
  /** Replication mutation ids this handle's own writes were allocated, pending their settlement. */
  const authoredMutations = new Set<string>();
  const listeners = new Set<(status: LoroDocumentStatus<Doc>) => void>();
  const documentListeners = new Set<(doc: Doc) => void>();

  const publish = (next: LoroDocumentStatus<Doc>) => {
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
        // A write carries its own delta and never the operations a parked re-offer left
        // undelivered, so accepting one does not close that gap — it only proves the store is
        // writable again, which is when the re-offer is worth making. `ready` waits on it: a field
        // still missing operations this session authored is not durable.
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
  const watch: Watch<LoroFieldCapability<Projection>> = client.watchQuery(
    options.capability as FunctionReference<"query">,
    options.args,
  ) as Watch<LoroFieldCapability<Projection>>;
  let refreshTail = Promise.resolve();
  let unrepaired: LoroRewindCause | undefined;
  const rewindTo = (replacement: Doc, cause: LoroRewindCause) => {
    // Hand over the retiring session before dropping it: it holds the only copy of the operations
    // the replacement lacks, and a listener that wants to show or re-author them has no other way
    // to reach them once this returns.
    publish({ cause, discarded: doc, state: "rebind" });
    unsubscribeUpdates();
    doc = replacement;
    unsubscribeUpdates = subscribeDocumentUpdates(doc, write);
    for (const listener of documentListeners) listener(doc);
  };
  /**
   * Reconcile this session against durable state after a write did not land.
   *
   * A rejected write is not by itself a verdict on what it carried: a terminated worker, a
   * suspended runtime, and an indeterminate mutation all reject a write the store would have
   * accepted, and rewinding on those deletes text nobody refused. So the operations durable state
   * is missing are re-derived and offered once more through the same authorized mutation, and the
   * handle rewinds only for a failure that proves a verdict — see {@link isRefusal}. Any other
   * outcome, including one this handle cannot classify, keeps the session and parks its cause in
   * `unrepaired` for the next write or capability change to re-offer. `retire` skips the offer for
   * an authoritative settlement, which has already refused these operations downstream of this
   * device.
   */
  const repairFromDurableSnapshot = async (cause: LoroRewindCause, retire: boolean) => {
    // A settlement may race edits made immediately after the rejected edit. Wait until the local
    // durability queue is momentarily stable, then verify no new edit landed while reading.
    while (!closed) {
      const observedEpoch = writeEpoch;
      await queue;
      if (observedEpoch !== writeEpoch) continue;
      const snapshot = await snapshotRead(capability.table, capability.rowId, capability.field);
      if (observedEpoch !== writeEpoch) continue;
      // Without a durable snapshot there is nothing to rewind to, and leaving the handle in
      // `rebind` would strand every status consumer on a transition that can never complete.
      if (snapshot === undefined) {
        throw new Error(
          `Durable Loro state for ${capability.table}.${capability.field} on ${capability.rowId} no longer exists, so this handle cannot rewind to it.`,
        );
      }
      // A fresh session, never the refused document: its dropped operations still hold their
      // `(peer, counter)` identities, and re-minting those counters under the same peer with
      // different content is the one divergence a CRDT cannot heal.
      const replacement = options.create();
      replacement.import(new Uint8Array(snapshot));
      if (!retire) {
        const missing = missingOperations(doc, replacement);
        if (missing === undefined) {
          // The write landed after all, or another lane made it durable. Nothing was lost, so the
          // document keeps its identity and every binding attached to it stays attached.
          unrepaired = undefined;
          if (!closed && pendingWrites === 0) publish({ state: "ready" });
          return;
        }
        // Reading a span commits the session, so an operation the editor left open becomes an
        // ordinary local update on the way out. Let that update take the normal path: offering
        // these bytes alongside it would put two writes carrying the same operations in flight,
        // and whichever arrived second would be refused for carrying nothing new.
        if (observedEpoch !== writeEpoch) continue;
        try {
          await applyUpdate(missing);
          unrepaired = undefined;
          if (!closed && pendingWrites === 0) publish({ state: "ready" });
          return;
        } catch (reason: unknown) {
          const error = reason instanceof Error ? reason : new Error(String(reason));
          if (!isRefusal(reason)) {
            // The re-offer failed without a verdict, so nothing has yet refused these operations
            // and destroying them would repeat the loss this re-offer exists to prevent. Keep the
            // session and re-offer when the field is next writable. The failure a caller is owed
            // was already recorded when the original write rejected, so only the status is
            // published here.
            unrepaired = cause;
            if (!closed) publish({ error, state: "error" });
            return;
          }
          // A refusal carries the verdict this rewind reports, in place of the transport failure
          // the original write rejected with.
          cause = rewindCause(error);
        }
      }
      unrepaired = undefined;
      rewindTo(replacement, cause);
      if (pendingWrites === 0) publish({ state: "ready" });
      return;
    }
  };
  const enqueueRepair = (cause: LoroRewindCause, retire: boolean) => {
    refreshTail = refreshTail
      .then(async () => await repairFromDurableSnapshot(cause, retire))
      .catch((reason: unknown) => {
        // Durable state was unreadable, so nothing proved these operations unacceptable. Keep the
        // document and retry when the field is next readable rather than deleting authored text on
        // the strength of a failure that never reached the store.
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
        // A restarted runtime re-attaches this watch and re-fires it, so this is the first moment
        // after an unreachable store becomes readable again at which the operations it never
        // received can be offered a second time.
        if (unrepaired !== undefined) {
          const cause = unrepaired;
          unrepaired = undefined;
          try {
            await repairFromDurableSnapshot(cause, false);
          } catch (reason: unknown) {
            // Nothing answered, so nothing refused these operations, and this token is the only
            // record that they are still owed a durable home. A retry that consumes it and then
            // fails — a snapshot read rejected by a runtime still starting, a field that has not
            // reappeared yet — leaves the next watch fire with nothing to re-offer, and the text
            // is gone at the next reload. `enqueueRepair` restores it for the same reason.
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
    // The settlement channel is client-wide and one function serves every row of a field, so a
    // refusal arriving here may belong to any writer on this client — including the raw `apply`
    // call an application makes for a row this handle does not address. Retiring on one of those
    // discards text whose own writer was never refused, so the mutation id decides: only a
    // settlement for a write this handle authored is a verdict on what this handle holds.
    if (!authoredMutations.delete(settlement.mutationId)) return;
    if (
      settlement.outcome === "applied" ||
      settlement.functionName !== getFunctionName(options.apply) ||
      closed
    ) {
      return;
    }
    // The local mutation already succeeded, so nothing else has reported this refusal. Report it
    // before rewinding rather than letting the return to `ready` imply the edits survived.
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
    // A write failure already reached every `onStatus` listener, so re-throwing it here would make
    // an ordinary cleanup path reject for a failure the app has already been told about.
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
        // Drain the repair chain before the handle is closed, not after. A write that failed
        // enqueued a repair holding the only copy of what it carried: `client.mutation` is
        // local-first, so a rejected write never reached local storage either and those operations
        // exist nowhere but this in-memory session. `repairFromDurableSnapshot` stops on `closed`,
        // so setting it first abandons that repair without running it — silently, because `close`
        // does not rethrow `unreportedWriteFailure`. Editor teardown and a document switch are the
        // two moments this runs, which is where the whole-body delete came from. Local updates are
        // already unsubscribed, so nothing new can enter the queue while it drains.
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
  doc: LoroDoc,
  write: (update: Uint8Array) => Promise<void>,
): () => void {
  return doc.subscribeLocalUpdates((update) => {
    void write(update).catch(() => undefined);
  });
}

function truncateCause(message: string): string {
  return message.length > 512 ? message.slice(0, 512) : message;
}

/**
 * Whether `error` is a verdict on the operations a write carried, rather than a failure to deliver
 * them.
 *
 * @remarks
 * Only a `ConvexError` is. It is the value application and component code raise as their own
 * answer, and the one error class every boundary between that code and this handle rebuilds as
 * itself: `serializeError`/`deserializeError` across the browser worker, `encodeError`/`decodeError`
 * across a replay. Every other failure arrives as a bare `Error` — a terminated worker, a closed
 * client, an indeterminate mutation, a dropped transport — and so does a crash in the mutation
 * handler, so a bare `Error` names no verdict and this handle must not read one into it. The codes
 * in `EMBEDDED_ERROR_CODES` cannot supply the missing verdict either: every one of them names an
 * infrastructure disposition, so a code is evidence for the transient case and never against it.
 */
function isRefusal(error: unknown): boolean {
  return error instanceof ConvexError;
}

function rewindCause(error: Error): LoroRewindCause {
  const code =
    error instanceof EmbeddedError
      ? error.code
      : // A native boundary rebuilds the failure from its message alone, so a code that crossed
        // one survives only as the marker that message carries.
        /\[convex-embedded:([A-Z_]+)\]/.exec(error.message)?.[1];
  return { code, message: truncateCause(error.message) };
}

/**
 * Operations `session` authored that `durable` does not have, or `undefined` when it has them all.
 *
 * @remarks
 * The span is expressed against `durable`'s own version, so every operation it names is one the
 * durable field is genuinely missing and each keeps the `(peer, counter)` identity it was authored
 * under. Re-offering it is a retry of the same operations, never a re-authoring of them.
 */
function missingOperations(session: LoroDoc, durable: LoroDoc): Uint8Array | undefined {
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

/** Names the revisions a settlement retained, so a report can say where the refused text went. */
function retainedRevisionSuffix(
  revisions: readonly { readonly table: string; readonly id: string; readonly revId: string }[],
): string {
  if (revisions.length === 0) return "";
  const names = revisions
    .map((revision) => `${revision.table}/${revision.id}@${revision.revId}`)
    .join(", ");
  return ` The row state they replaced was retained as ${names}.`;
}

function assertCapability(value: unknown): asserts value is LoroFieldCapability<unknown> {
  if (
    typeof value !== "object" ||
    value === null ||
    typeof (value as LoroFieldCapability<unknown>).table !== "string" ||
    typeof (value as LoroFieldCapability<unknown>).rowId !== "string" ||
    typeof (value as LoroFieldCapability<unknown>).field !== "string" ||
    typeof (value as LoroFieldCapability<unknown>).digest !== "string" ||
    typeof (value as LoroFieldCapability<unknown>).empty !== "boolean"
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

function assertEmptyCapability(capability: LoroFieldCapability<unknown>): void {
  if (!capability.empty) {
    throw new Error(
      "A first-touch e.loro field must have an empty-object projection; initialize structure through the LoroDoc so its causal history is durable.",
    );
  }
}
