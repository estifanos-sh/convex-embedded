import type {
  Held,
  RemoteInit,
  RuntimeIdentity,
  SerializedError,
  Term,
  WorkerRequest,
  WorkerResponse,
} from "../../worker/protocol";
import { safe } from "../../worker/identity";
import type { Build, Channels, Leave } from "../../../../../docs/spec/runtime/tabs.yaml";
import type { Knocked, Leased, Sought } from "../../../../../docs/spec/runtime/browser.yaml";

/** {@link Channels} {@link Knocked} */
export type Channel = "control" | "door" | `worker:${string}`;

/** {@link Channels} {@link Leave} */
export type Message =
  | { op: "seek"; workerId: string }
  | { op: "lead"; term: Term }
  // docs/spec/runtime/browser.yaml, Erased
  | { op: "erase"; term: Term }
  // docs/spec/runtime/browser.yaml, Coordinated; docs/spec/runtime/tabs.yaml, Judge
  | {
      carried: Held[];
      client: string;
      generation: number;
      held: boolean;
      hidden: boolean;
      identity: RuntimeIdentity;
      landed?: number;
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
  // docs/spec/runtime/kernel.yaml, Acked
  | { landed: number; op: "applied"; term: Term; workerId: string }
  | {
      client?: string;
      mutationIds: readonly string[];
      op: "keep";
      term: Term;
      workerId: string;
    }
  | { localConfigured: boolean; op: "attached"; term: Term }
  | { error: SerializedError; op: "rejected"; term: Term }
  // docs/spec/runtime/tabs.yaml, Build
  | { op: "apart"; release: string; term: Term }
  | { op: "response"; response: WorkerResponse; term: Term };

/** {@link Knocked} {@link Build} */
export type Frame = Message & { coordinationId: string; release: string };

export type BroadcastChannelLike = {
  addEventListener(type: "message", callback: (event: { data: Frame }) => void): void;
  close(): void;
  postMessage(message: Frame): void;
  removeEventListener(type: "message", callback: (event: { data: Frame }) => void): void;
};

export type LockManagerLike = {
  request<T>(
    name: string,
    options: { signal: AbortSignal },
    callback: () => T | Promise<T>,
  ): Promise<T>;
};

export function channelName(scope: string, channel: Channel): string {
  return `${scope}:${channel}`;
}

export function storageOwnerLockName(identity: RuntimeIdentity): string {
  return `convex-embedded:storage-owner:${safe(identity.storageId)}`;
}

/** {@link Leased} */
export function storeName(scope: string): string {
  return `${scope}:store`;
}

export function workerName(scope: string, workerId: string): string {
  return `${scope}:worker:${workerId}`;
}

export function clientName(scope: string, client: string): string {
  return `${scope}:client:${client}`;
}

/** {@link Sought} */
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
