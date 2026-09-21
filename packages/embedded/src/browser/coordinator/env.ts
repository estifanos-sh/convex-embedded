import type { WorkerState } from "../runtime";
import type { InitRequest, WorkerResponse } from "../protocol";
import type { BroadcastChannelLike, LockManagerLike, Timer } from "./protocol";
import type { CoordinatorTimeouts } from "./state";

export interface CoordinatorEnv {
  assertCapabilities(): Promise<void> | void;
  channels: {
    open(name: string): BroadcastChannelLike;
  };
  clearTimer(timer: Timer): void;
  closeSelf(): void;
  locks: LockManagerLike;
  openRuntime(request: InitRequest, post: (response: WorkerResponse) => void): Promise<WorkerState>;
  postLocal(response: WorkerResponse): void;
  randomId(prefix: string): string;
  setTimer(callback: () => void, ms: number): Timer;
  timeouts: CoordinatorTimeouts;
}

export type WorkerGlobalLike = {
  close?: () => void;
  onmessage?: ((event: { data: unknown }) => void) | null;
  postMessage?: (message: unknown) => void;
};

declare const self: WorkerGlobalLike | undefined;
declare const navigator: { locks?: LockManagerLike } | undefined;

export async function assertRuntimeCapabilities(): Promise<void> {
  assertDedicatedWorkerGlobal();
  if (typeof globalValue("Worker") !== "function") {
    throw new Error("ConvexEmbeddedClient browser runtime requires Dedicated Worker support.");
  }
  if (typeof globalValue("BroadcastChannel") !== "function") {
    throw new Error("ConvexEmbeddedClient browser runtime requires BroadcastChannel support.");
  }
  requiredLockManager();
  if (
    globalValue("crossOriginIsolated") !== true ||
    typeof globalValue("SharedArrayBuffer") !== "function"
  ) {
    throw new Error(
      "ConvexEmbeddedClient browser storage requires cross-origin isolation and SharedArrayBuffer support.",
    );
  }
}

// Outside a worker (tests under Node) there is no `self`; one stand-in keeps the same shape.
const standIn: WorkerGlobalLike = {};

export function workerGlobal(): WorkerGlobalLike {
  return typeof self === "undefined" ? standIn : self;
}

export function requiredLockManager(): LockManagerLike {
  const locks = typeof navigator === "undefined" ? undefined : navigator.locks;
  if (!locks || typeof locks.request !== "function") {
    throw new Error("ConvexEmbeddedClient browser runtime requires Web Locks support.");
  }
  return locks;
}

function assertDedicatedWorkerGlobal(): void {
  const ctor = globalValue("DedicatedWorkerGlobalScope");
  if (typeof ctor !== "function" || !(workerGlobal() instanceof ctor)) {
    throw new Error("ConvexEmbeddedClient browser runtime requires Dedicated Worker support.");
  }
}

function globalValue(name: string): unknown {
  const value: unknown = Reflect.get(globalThis, name);
  return value;
}
