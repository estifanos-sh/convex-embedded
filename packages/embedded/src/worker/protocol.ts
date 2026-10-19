import { ConvexError, type Value as ConvexValue } from "convex/values";

import {
  EmbeddedError,
  IndeterminateMutationError,
  StoreEndedError,
  type EmbeddedErrorCode,
} from "../lib/error";
import type { ConnectionFrame } from "../runtime/connection";
import type { AdmissionCode, CapabilityCode } from "../lib/refusal";
import type { Program } from "../browser/program";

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
import type { WatchPatch } from "../runtime/patch";
import type { Span } from "../runtime/trace";

/** One leader's term: its fence and the worker that holds it, which leads at most once. */
export interface Term {
  fence: string;
  leaderId: string;
}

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
  convexClientHeader?: string;
  moduleGraphHash: string;
  contractId: string;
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
export type ProgramImage = Pick<Program, "icu" | "metadata" | "module">;

/**
 * What the page sends the worker. A port method crosses as one `call` under its own path; the
 * rest is what a call cannot say: the worker's opening and closing, a watch subscription, whether
 * the page observes spans, the device's network hint, and the answer to an auth token request.
 */
export type WorkerRequest =
  | InitRequest
  | { args: unknown[]; id: number; op: "call"; path: RunnerPath }
  | {
      args: Record<string, unknown>;
      id: number;
      name: string;
      op: "watch.open";
      /** The token provider the page made the watch as, in the page's numbers. */
      provider?: number;
      watchId: number;
    }
  | { id: number; op: "watch.close"; watchId: number }
  | { id: number; op: "observe"; spans: boolean }
  | { id: number; online: boolean; op: "network" }
  | {
      authRequestId: number;
      error?: SerializedError;
      id: number;
      op: "auth";
      /** The page's token provider the token came from, in the page's numbers. */
      provider?: number;
      /** Set when the session is bound to a provider the page has since replaced. */
      replaced?: true;
      token?: string | null;
    }
  /**
   * The page installed the token provider it numbered `provider`, which replaces `replaces`;
   * `source` when the page answers its token requests, `hosted` when a deployment can accept the
   * identity it names.
   */
  | {
      hosted: boolean;
      id: number;
      op: "install";
      provider: number;
      replaces?: number;
      source: boolean;
    }
  /** `compiling`: the page compiles the artifact's module and posts it in a `program` frame. */
  | { compiling?: true; id: number; op: "owner" }
  /** Unanswered; without `program` the page's compile failed and the worker compiles its own. */
  | { id: number; op: "program"; program?: ProgramImage }
  | { id: number; op: "close" }
  /** Deletes the scope's store and reopens it; answered once this worker reaches the fresh one. */
  | { id: number; op: "reset" };

export type WorkerResponse =
  /** `at`: a mutation's commit; no watch answer read before it follows the result. */
  | { at?: Committed; error?: SerializedError; id: number; op: "result"; result?: unknown }
  /** `at`: the commit the answer was read at. */
  | { at?: Committed; op: "watch.value"; value: unknown; watchId: number }
  | { at?: Committed; op: "watch.patch"; patch: WatchPatch; watchId: number }
  | { error: SerializedError; op: "watch.error"; watchId: number }
  | { op: "span"; span: Span }
  | { frame: WorkerFrame; op: "connection" }
  /** `runner` holds the replication session of `leader`'s term; none until a page claims it. */
  | { leader: string; op: "owner"; runner?: string }
  /** The core reads the token of the page's provider `provider`. */
  | { authRequestId: number; forceRefreshToken: boolean; op: "auth"; provider: number }
  /** The provider's `onChange`: whether it names an identity, once. */
  | { authenticated: boolean; op: "identity"; provider: number }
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
  /** An application's `ConvexError`, whose `data` crosses beside it. */
  convex?: true;
}

export function deserializeError(error: SerializedError): Error {
  if (error.convex !== undefined) {
    const out = new ConvexError(error.data ?? null);
    out.message = error.message;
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
  // oxlint-disable-next-line shape/no-untyped-error
  const out = new Error(error.message);
  out.name = error.name ?? "Error";
  out.stack = error.stack;
  return out;
}

export function serializeError(error: unknown): SerializedError {
  if (error instanceof ConvexError) {
    return {
      convex: true,
      data: error.data,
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
