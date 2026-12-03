import type {
  Held,
  RemoteInit,
  RuntimeIdentity,
  SerializedError,
  Term,
  WorkerRequest,
  WorkerResponse,
} from "../../worker/protocol";
import type { Leave } from "../../../../../docs/spec/runtime/tabs.yaml";

/**
 * The channels of one storage scope. Each frame reaches every other open channel of its name, so
 * a name more than two workers hold carries only what every one of them must hear:
 *
 * - `control`: every worker listens; it carries each term's `lead` and `resetting` once, and each
 *   worker's `seek`, which a leader of another build hears and fails on.
 * - `door`: the leader alone listens; a worker opens it, posts its `attach`, and closes it in the
 *   same task, so the frame reaches the leader and no one else.
 * - `worker:<id>`: one follower's pair with its leader, each holding one handle; every frame
 *   between them crosses it.
 */
export type Channel = "control" | "door" | `worker:${string}`;

/**
 * What the workers of one storage scope say to each other. `seek`, `lead` and `resetting` cross
 * the control channel, `attach` the door, and the rest a follower's pair under the term, its last
 * `ended` ({@link Leave}).
 */
export type Message =
  | { op: "seek"; workerId: string }
  | { op: "lead"; term: Term }
  /** The term's leader is deleting the store: followers hold their requests for the next term. */
  | { op: "resetting"; term: Term }
  /**
   * A worker of `client` attaches to the term, carrying every request its page has not settled:
   * `held` when its page's provider held the replication session, `hidden` when its page is
   * hidden, `reset` when its last term ended by a reset.
   */
  | {
      carried: Held[];
      client: string;
      generation: number;
      held: boolean;
      hidden: boolean;
      identity: RuntimeIdentity;
      op: "attach";
      remote?: RemoteInit;
      reset: boolean;
      storagePath: string;
      term: Term;
      workerId: string;
    }
  | { op: "request"; request: WorkerRequest; term: Term; workerId: string }
  | { op: "ended"; term: Term; workerId: string }
  | { mutationIds: readonly string[]; op: "ack"; term: Term; workerId: string }
  | {
      client?: string;
      mutationIds: readonly string[];
      op: "keep";
      term: Term;
      workerId: string;
    }
  | { localConfigured: boolean; op: "attached"; term: Term }
  | { error: SerializedError; op: "rejected"; term: Term }
  | { op: "response"; response: WorkerResponse; term: Term };

/**
 * A message on the wire. Every frame of this build carries its coordination id, which pins the
 * layout; a frame without it comes from another build and fails the scope closed.
 */
export type Frame = Message & { coordinationId: string };

export type BroadcastChannelLike = {
  addEventListener(type: "message", callback: (event: { data: Frame }) => void): void;
  close(): void;
  postMessage(message: Frame): void;
  removeEventListener(type: "message", callback: (event: { data: Frame }) => void): void;
};

export type LockManagerLike = {
  request<T>(
    name: string,
    options: { signal?: AbortSignal },
    callback: () => T | Promise<T>,
  ): Promise<T>;
};

export function channelName(scope: string, channel: Channel): string {
  return `${scope}:${channel}`;
}

export function storageOwnerLockName(identity: RuntimeIdentity): string {
  return `convex-embedded:storage-owner:${safe(identity.storageId)}`;
}

/**
 * Held by the worker that opened the scope's store until it ends. A page's storage-owner lock
 * drops when the page unloads, before WebKit has ended that page's worker and closed the store's
 * access handles; the next owner's worker opens the files once this lock is granted, which WebKit
 * can grant before the last of them has closed (`Opfs`).
 */
export function storeName(scope: string): string {
  return `${scope}:store`;
}

export function workerName(scope: string, workerId: string): string {
  return `${scope}:worker:${workerId}`;
}

export function clientName(scope: string, client: string): string {
  return `${scope}:client:${client}`;
}

/** The value as a canonical leader fence, or `undefined`. */
export function fence(value: unknown): string | undefined {
  return typeof value === "string" && /^(0|[1-9][0-9]*)$/.test(value) ? value : undefined;
}

export function compareFence(left: string, right: string): -1 | 0 | 1 {
  if (left.length !== right.length) return left.length < right.length ? -1 : 1;
  if (left === right) return 0;
  return left < right ? -1 : 1;
}

export function sameTerm(left: Term, right: Term): boolean {
  return left.fence === right.fence && left.leaderId === right.leaderId;
}

function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}
