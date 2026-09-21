import { deferred, type Deferred } from "../../lib/promise";
import { REPLAY_SAFE } from "../../runtime/runner";
import { serializeError, type WorkerRequest, type WorkerResponse } from "../protocol";
import type { CoordinatorEnv } from "./env";
import type { Timer } from "./protocol";

type WatchOpen = Extract<WorkerRequest, { op: "watch.open" }>;

interface StoredEntry {
  accepted: boolean;
  ackTimer?: Timer;
  request: WorkerRequest;
  sent: boolean;
  settled: Deferred<void>;
}

/**
 * The page's requests in flight across leader terms: what a new leader must see again, and what
 * a lost term settles as indeterminate instead.
 */
export class RequestOutbox {
  private readonly desired = new Map<number, WatchOpen>();
  private readonly entries = new Map<number, StoredEntry>();

  constructor(
    private readonly env: Pick<CoordinatorEnv, "clearTimer" | "setTimer">,
    private readonly post: (response: WorkerResponse) => void,
  ) {}

  record(request: WorkerRequest): void {
    if (request.op === "watch.open") {
      this.desired.set(request.watchId, request);
    }
    if (request.op === "watch.close") {
      this.desired.delete(request.watchId);
      this.cancelPendingWatchStart(request.watchId);
    }
    this.ensureEntry(request);
  }

  markSent(requestId: number): void {
    const entry = this.entries.get(requestId);
    if (entry) entry.sent = true;
  }

  confirm(requestId: number): void {
    const entry = this.entries.get(requestId);
    if (!entry) return;
    this.clearAckTimer(entry);
  }

  complete(response: WorkerResponse): void {
    if (response.op === "accepted") {
      const entry = this.entries.get(response.id);
      if (!entry) return;
      entry.accepted = true;
      this.confirm(response.id);
      return;
    }
    if (response.op !== "result") return;
    const entry = this.entries.get(response.id);
    if (!entry) return;
    this.clearAckTimer(entry);
    this.entries.delete(response.id);
    entry.settled.resolve();
  }

  armAckTimer(requestId: number, ms: number, onTimeout: () => void): void {
    const entry = this.entries.get(requestId);
    if (!entry) return;
    this.clearAckTimer(entry);
    entry.ackTimer = this.env.setTimer(() => {
      const current = this.entries.get(requestId);
      if (current?.ackTimer === undefined) return;
      current.ackTimer = undefined;
      onTimeout();
    }, ms);
  }

  clearAllAckTimers(): void {
    for (const entry of this.entries.values()) this.clearAckTimer(entry);
  }

  ownershipRequests(): WorkerRequest[] {
    const requests: WorkerRequest[] = [...this.desired.values()];
    for (const [requestId, entry] of this.entries) {
      const request = entry.request;
      if (request.op === "watch.open" && this.desired.has(request.watchId)) continue;
      if (entry.sent && !replaySafe(request)) {
        const error = indeterminateOperationError(request);
        this.clearAckTimer(entry);
        this.entries.delete(requestId);
        this.post({ error: serializeError(error), id: request.id, op: "result" });
        entry.settled.reject(error);
        continue;
      }
      requests.push(request);
    }
    return requests;
  }

  rejectAll(error: unknown): void {
    this.clearAllAckTimers();
    for (const entry of this.entries.values()) {
      const { request } = entry;
      const settleError =
        entry.accepted && request.op === "call" && request.path === "mutation"
          ? indeterminateMutationError()
          : error;
      this.post({ error: serializeError(settleError), id: request.id, op: "result" });
      entry.settled.reject(settleError);
    }
    this.entries.clear();
    for (const request of this.desired.values()) {
      this.post({
        error: serializeError(error),
        op: "watch.error",
        watchId: request.watchId,
      });
    }
    this.desired.clear();
  }

  private ensureEntry(request: WorkerRequest): StoredEntry {
    const existing = this.entries.get(request.id);
    if (existing) return existing;
    const entry: StoredEntry = {
      accepted: false,
      request,
      sent: false,
      settled: deferred(),
    };
    entry.settled.promise.catch(() => undefined);
    this.entries.set(request.id, entry);
    return entry;
  }

  private cancelPendingWatchStart(watchId: number): void {
    for (const [requestId, entry] of this.entries) {
      if (entry.request.op !== "watch.open" || entry.request.watchId !== watchId) continue;
      this.clearAckTimer(entry);
      this.entries.delete(requestId);
      this.post({ id: entry.request.id, op: "result" });
      entry.settled.resolve();
    }
  }

  private clearAckTimer(entry: StoredEntry): void {
    if (entry.ackTimer === undefined) return;
    this.env.clearTimer(entry.ackTimer);
    entry.ackTimer = undefined;
  }
}

function indeterminateMutationError(): Error {
  const error = new Error(
    "The mutation was accepted but its result was lost during a runtime ownership change.",
  );
  error.name = "ConvexEmbeddedMutationIndeterminateError";
  return error;
}

function indeterminateOperationError(request: WorkerRequest): Error {
  const operation =
    request.op === "call" && request.path === "route"
      ? `hosted ${String(request.args[2])}`
      : "browser operation";
  const error = new Error(
    `The ${operation} may have completed before browser runtime ownership changed; Embedded will not execute it again.`,
  );
  error.name = "ConvexEmbeddedOperationIndeterminateError";
  return error;
}

// `route` answers only for a query without side effects; a subscription or hint frame is
// idempotent, while an auth answer belongs to the leader that asked.
function replaySafe(request: WorkerRequest): boolean {
  if (request.op !== "call") return request.op !== "auth";
  if (request.path === "route") return request.args[2] === "query";
  return REPLAY_SAFE.has(request.path);
}
