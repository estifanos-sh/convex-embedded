import { Failure } from "../runtime/failure";
import type { UserIdentity } from "convex/server";
import { ConvexError, type Value as ConvexValue } from "convex/values";

import {
  EmbeddedError,
  IndeterminateMutationError,
  StoreEndedError,
  type EmbeddedErrorCode,
} from "../lib/error";
import type { ConnectionFrame } from "../runtime/connection";
import type { AdmissionCode, CapabilityCode } from "../lib/refusal";
import type { Program } from "./program";

/**
 * A connection frame the worker produces; `fence` orders the frames of one leader term across
 * the worker boundary, and `turned` marks the frame of a remote turn the store consumed.
 */
export interface WorkerFrame extends ConnectionFrame {
  readonly turned?: true;
  readonly fence?: {
    readonly leader: string;
    readonly incarnation: string;
    readonly generation: number;
    readonly sequence: number;
  };
}
import type { RunnerPath } from "../runtime/runner";
import type { Committed } from "../runtime/watch";
import type { Span } from "../runtime/trace";

/** The page's port to its worker; the frames cross typed by this build, which the worker admits. */
export type EmbeddedWorker = {
  addEventListener(type: "message", callback: (event: { data: WorkerResponse }) => void): void;
  addEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  close?(): void;
  postMessage(message: WorkerRequest): void;
  removeEventListener(type: "message", callback: (event: { data: WorkerResponse }) => void): void;
  removeEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  start?(): void;
  terminate?(): void;
};

export interface RuntimeIdentity {
  moduleGraphHash: string;
  packageVersion: string;
  contractId: string;
  schemaHash: string;
  storageId: string;
  storageBindingId: string;
}

export interface RemoteInit {
  authFetchToken: boolean;
  convexClientHeader?: string;
  moduleGraphHash: string;
  operationTimeoutMs?: number;
  contractId: string;
  receiveTimeoutMs?: number;
  schemaHash: string;
  url: string;
}

export interface InitRequest {
  id: number;
  identity?: RuntimeIdentity;
  op: "init";
  remote?: RemoteInit;
  runnerId: string;
  storagePath: string;
  storageOwner?: boolean;
  /** The owner page compiles the artifact's module and posts it in a `program` frame after this. */
  compiling?: boolean;
}

/** The artifact's module an owner page compiled, handed over once it is ready. */
export type ProgramImage = Pick<Program, "metadata" | "module" | "streamed">;

/**
 * What the page sends the worker. A port method crosses as one `call` under its own path; the
 * rest is what a call cannot say: the worker's opening and closing, a watch subscription, whether
 * the page observes spans, the device's network hint, and the answer to an auth token request.
 */
export type WorkerRequest =
  | InitRequest
  | { args: unknown[]; id: number; op: "call"; path: RunnerPath; runnerId: string }
  | {
      args: Record<string, unknown>;
      auth?: UserIdentity | null;
      id: number;
      name: string;
      op: "watch.open";
      runnerId: string;
      watchId: number;
    }
  | { id: number; op: "watch.close"; runnerId: string; watchId: number }
  | { id: number; op: "observe"; runnerId: string; spans: boolean }
  | { id: number; online: boolean; op: "network"; runnerId: string }
  | {
      authRequestId: number;
      error?: SerializedError;
      id: number;
      op: "auth";
      /** The page's token provider the token came from, counted by its auth state. */
      provider?: number;
      /** Set when the session is bound to a provider the page has since replaced. */
      replaced?: true;
      runnerId: string;
      token?: string | null;
    }
  /** `compiling`: the page compiles the artifact's module and posts it in a `program` frame. */
  | { compiling?: true; id: number; op: "owner"; runnerId: string }
  /** Unanswered; without `program` the page's compile failed and the worker compiles its own. */
  | { id: number; op: "program"; program?: ProgramImage; runnerId: string }
  | { id: number; op: "close"; runnerId: string }
  /** Deletes the scope's store and reopens it; answered once this worker reaches the fresh one. */
  | { id: number; op: "reset"; runnerId: string };

export type WorkerResponse =
  /** `at`: a mutation's commit; no watch answer read before it follows the result. */
  | { at?: Committed; error?: SerializedError; id: number; op: "result"; result?: unknown }
  | { id: number; mutationId: string; op: "accepted" }
  /** `at`: the commit the answer was read at. */
  | { at?: Committed; op: "watch.value"; value: unknown; watchId: number }
  | { at?: Committed; op: "watch.patch"; patch: WatchPatch; watchId: number }
  | { error: SerializedError; op: "watch.error"; watchId: number }
  | { op: "span"; span: Span }
  | { frame: WorkerFrame; op: "connection" }
  /** The store moved to the identity partition `key`; every page judges whether it still runs. */
  | { key: string; op: "partition" }
  /** `runner` holds the replication session of `leader`'s term; none until a page claims it. */
  | { leader: string; op: "owner"; runner?: string }
  /** `rejected`: whether any settlement in the tick was refused; a field handle refreshes on it. */
  /** `provider`: the token provider the session is bound to, once its first token bound it. */
  | { authRequestId: number; forceRefreshToken: boolean; op: "auth"; provider?: number }
  /** The worker holds its own lock from now until it dies; the page watches it for that death. */
  | { op: "leased" }
  | { error: SerializedError; op: "terminal" };

export interface SerializedError {
  embeddedCode?: EmbeddedErrorCode;
  refusal?: AdmissionCode | CapabilityCode;
  /** A rejected write's `ConvexError` data, as `EmbeddedError.data` carries it. */
  data?: ConvexValue;
  message: string;
  name?: string;
  stack?: string;
  convex?: string;
}

/**
 * One edit of a watch answer at `path` (object keys and array indexes from the root): a value set
 * or a key removed there, or the window `[at, at + cut)` of the array or string there replaced by
 * `insert`.
 */
export type WatchEdit =
  | { path: Array<string | number>; value: unknown }
  | { path: Array<string | number>; remove: true }
  | { at: number; cut: number; insert: string | unknown[]; path: Array<string | number> };

/** The edits that turn the answer a subscriber last received into the new one. */
export interface WatchPatch {
  edits: WatchEdit[];
}

export function deserializeError(error: SerializedError): Error {
  if (error.convex !== undefined) {
    const out = Failure.decode(error.convex);
    if (error.stack !== undefined) out.stack = error.stack;
    return out;
  }
  if (error.embeddedCode !== undefined) {
    const out =
      error.embeddedCode === "EMBEDDED_COMMIT_INDETERMINATE"
        ? new IndeterminateMutationError(error.message)
        : error.embeddedCode === "EMBEDDED_STORE_ENDED"
          ? new StoreEndedError(error.message)
          : new EmbeddedError(error.embeddedCode, error.message, {
              ...(error.refusal === undefined ? {} : { refusal: error.refusal }),
              ...("data" in error ? { data: error.data } : {}),
            });
    if (error.name !== undefined) out.name = error.name;
    if (error.stack !== undefined) out.stack = error.stack;
    return out;
  }
  // An error without a code is the application's own, thrown by its function: it crosses as it was.
  // ast-grep-ignore: no-untyped-error
  const out = new Error(error.message);
  out.name = error.name ?? "Error";
  out.stack = error.stack;
  return out;
}

export function serializeError(error: unknown): SerializedError {
  if (error instanceof ConvexError) {
    return {
      convex: Failure.encode(error),
      message: error.message,
      name: error.name,
      stack: error.stack,
    };
  }
  if (error instanceof Error) {
    return {
      embeddedCode: error instanceof EmbeddedError ? error.code : undefined,
      ...(error instanceof EmbeddedError && error.refusal !== undefined
        ? { refusal: error.refusal }
        : {}),
      ...(error instanceof EmbeddedError && "data" in error ? { data: error.data } : {}),
      message: error.message,
      name: error.name,
      stack: error.stack,
    };
  }
  return { message: String(error) };
}
