import type {
  RemoteInit,
  RuntimeIdentity,
  SerializedError,
  WorkerRequest,
  WorkerResponse,
} from "../protocol";
import { CURRENT_BROWSER_COORDINATION_CONTRACT_ID } from "./contract";

export type Timer = ReturnType<typeof globalThis.setTimeout>;

export const BrowserCoordinationContractId = CURRENT_BROWSER_COORDINATION_CONTRACT_ID;

/** One leader's term: its fence and the worker that holds it, which leads at most once. */
export interface Term {
  fence: string;
  leaderId: string;
}

/**
 * What the workers of one storage scope say to each other. `seek` and `lead` cross the scope's
 * control channel; the rest cross the addressed worker's own channel under the leader's term.
 */
export type Message =
  | { op: "seek"; workerId: string }
  | { op: "lead"; term: Term }
  /** The term's leader is deleting the store: followers hold their requests for the next term. */
  | { op: "resetting"; term: Term }
  | {
      identity: RuntimeIdentity;
      op: "attach";
      remote?: RemoteInit;
      storagePath: string;
      term: Term;
      workerId: string;
    }
  | { op: "request"; request: WorkerRequest; term: Term; workerId: string }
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
  request<T>(name: string, callback: () => T | Promise<T>): Promise<T>;
};

export function controlChannelName(storageId: string): string {
  return `convex-embedded:storage:${safe(storageId)}:control`;
}

export function storageOwnerLockName(identity: RuntimeIdentity): string {
  return `convex-embedded:storage-owner:${safe(identity.storageId)}`;
}

export function workerName(scope: string, workerId: string): string {
  return `${scope}:worker:${workerId}`;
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
