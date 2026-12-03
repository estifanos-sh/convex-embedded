import { ConvexError, type Value as ConvexValue } from "convex/values";

import {
  EmbeddedError,
  IndeterminateMutationError,
  StoreEndedError,
  type EmbeddedErrorCode,
} from "../lib/error";
import type { ConnectionFrame } from "../client/connection";
import type { AdmissionCode, CapabilityCode } from "../lib/refusal";
import type { Program } from "../browser/program";

/** A connection frame the worker produces; `fence` names the leader term that produced it. */
export interface WorkerFrame extends ConnectionFrame {
  readonly fence?: { readonly leader: string; readonly incarnation: string };
}
import type { RunnerPath } from "../client/runner";
import type { WatchPatch } from "../client/patch";
import type { Span } from "../client/trace";
import type { Transition } from "../../../../docs/spec/queries/watches.yaml";
import type { Receipt } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";

/** One leader's term: its fence and the worker that holds it, which leads at most once. */
export interface Term {
  fence: string;
  leaderId: string;
}

/** A request a worker carries to the term it attaches to, unsettled: `sent` to a term before. */
export interface Held {
  request: WorkerRequest;
  sent: boolean;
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
  /** The page's network hint was down as it started its worker. */
  offline?: true;
}

export interface InitRequest {
  client: string;
  generation: number;
  carried?: Held[];
  id: number;
  identity?: RuntimeIdentity;
  op: "init";
  remote?: RemoteInit;
  runnerId: string;
  storagePath: string;
  storageOwner?: boolean;
  /** The owner page compiles the artifact's module and posts it in a `program` frame after this. */
  compiling?: boolean;
  /** The newest fence the page's coordinators heard, which a promotion's fence rises above. */
  floor?: string;
  /** The page was hidden as it started its worker ({@link Shown}). */
  hidden?: true;
}

/** The artifact's module an owner page compiled, handed over once it is ready. */
export type ProgramImage = Pick<Program, "module">;

/**
 * What the page sends the worker. A port method crosses as one `call` under its own path; the
 * rest is what a call cannot say: the worker's opening and closing, a watch subscription, whether
 * the page observes spans, the device's network hint, and the answer to an auth token request.
 * Any of them carries `acknowledged`, the mutations whose answers the page took from this worker
 * since it last posted to it, whose receipts go before the frame runs ({@link Receipt}).
 */
export type WorkerRequest = Asked & { acknowledged?: string[] };

type Asked =
  | InitRequest
  | { args: unknown[]; id: number; op: "call"; path: RunnerPath }
  | {
      args: Record<string, unknown>;
      id: number;
      name: string;
      op: "watch.open";
      watchId: number;
    }
  | { id: number; op: "watch.close"; watchId: number }
  | { id: number; op: "observe"; spans: boolean }
  /** `client` names an ended client whose lock the page holds, none of its frames left. */
  | { client?: string; id: number; mutationIds: string[]; op: "keep" }
  | { id: number; online: boolean; op: "network" }
  /** The page was shown or hidden ({@link Shown}). */
  | { id: number; op: "visibility"; visible: boolean }
  | {
      authRequestId: number;
      error?: SerializedError;
      id: number;
      op: "auth";
      token?: string | null;
    }
  /**
   * The page set its token source (`source` when it answers token requests, none for a clear):
   * `fresh` when the application set it now, or the page's provider held the replication session
   * of the term or worker before.
   */
  | { fresh: boolean; id: number; op: "install"; source: boolean }
  /** Unanswered; without `program` the page's compile failed and the worker compiles its own. */
  | { id: number; op: "program"; program?: ProgramImage }
  | { id: number; op: "close" }
  /**
   * The page is leaving: the worker lets go of the store's files at once and then ends, so its
   * store lock is released only after every file closed. Unanswered.
   */
  | { id: number; op: "depart" }
  /** Deletes the scope's store and reopens it; answered once this worker reaches the fresh one. */
  | { id: number; op: "reset" };

/** One watch's answer in a transition the worker posts ({@link Transition}). */
export type WatchAnswer =
  | { value: unknown; watchId: number }
  | { patch: WatchPatch; watchId: number }
  | { error: SerializedError; watchId: number };

export type WorkerResponse =
  | { error?: SerializedError; id: number; op: "result"; result?: unknown }
  /**
   * The landing a query's answer was told at, posted in order with the transitions' answers and
   * ahead of its result: the page names it in the mutations it makes after.
   */
  | { landed: number; op: "landed" }
  /**
   * The answers of one transition, each whole or as the edits from the one its subscriber holds,
   * posted in the order the core released them: before the result of any mutation whose commit
   * changed them. The page lands every one before any listener hears, and names the transition's
   * landing in the mutations it makes after.
   */
  | { answers: WatchAnswer[]; landed?: number; op: "watches" }
  /**
   * A turn of the core took the page's mutation `id`, posted after that turn's answers: the
   * answers posted before it may lack the write (docs/spec/queries/watches.yaml, Taken).
   */
  | { id: number; op: "taken" }
  /**
   * What one transition posted the page, in order, in one message: its answers, the landings and
   * results of the calls it told and the mutations it took ({@link Transition}).
   */
  | { frames: WorkerResponse[]; op: "frames" }
  | { op: "span"; span: Span }
  | { frame: WorkerFrame; op: "connection" }
  /** `runner`'s page's provider holds the replication session of `leader`'s term, if any does. */
  | { op: "owner"; runner?: string }
  /** The core reads the token of the page's source. */
  | { authRequestId: number; forceRefreshToken: boolean; op: "auth" }
  /** The source's `onChange`: whether it names an identity, once. */
  | { authenticated: boolean; op: "identity" }
  /** The worker holds its own lock from now until it dies; the page watches it for that death. */
  | { op: "leased" }
  | { op: "attached" }
  /** The newest fence the coordinator heard, which its page's next store worker rises above. */
  | { fence: string; op: "fence" }
  /** The leader asks its page to carry `client`'s frames once it ended, and then tell it `lost`. */
  | { client: string; op: "attend" }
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
