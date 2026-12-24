import { ConvexError, type Value as ConvexValue } from "convex/values";

import {
  ApplicationError,
  EmbeddedError,
  IndeterminateMutationError,
  RedactedError,
  StoreEndedError,
  type EmbeddedErrorCode,
} from "../lib/error";
import type { ConnectionFrame, EmbeddedLocalConnectionState } from "../client/connection";
import type { AdmissionCode, CapabilityCode, StorageCode } from "../lib/refusal";
import type { Reported } from "../storage/call";
import type { Program } from "../browser/program";

/** {@link Persisted} */
type LocalFrame =
  | Exclude<EmbeddedLocalConnectionState, { readonly status: "ready" }>
  | { readonly status: "ready" };

/** {@link Relayed} {@link TermLaw} */
export interface WorkerFrame extends Omit<ConnectionFrame, "local"> {
  readonly local?: LocalFrame;
  readonly fence?: { readonly leader: string; readonly incarnation: string };
}
import type { RunnerPath } from "../client/runner";
import type { WatchPatch } from "../client/patch";
import type { Span } from "../client/trace";
import type { Refetch } from "../../../../docs/spec/sync/auth/switch.yaml";
import type { Transition } from "../../../../docs/spec/queries/watches.yaml";
import type {
  Build,
  Failover,
  Judge,
  Receipt,
  Term as TermLaw,
} from "../../../../docs/spec/runtime/tabs.yaml";
import type { Shown } from "../../../../docs/spec/sync/auth/claims.yaml";
import type { Denial } from "../../../../docs/spec/mutations/revisions.yaml";
import type {
  Dialed,
  Instance,
  Persisted,
  Port,
  Relayed,
} from "../../../../docs/spec/runtime/client.yaml";
import type { Carried as CarriedCall } from "../../../../docs/spec/runtime/calls.yaml";

/** {@link TermLaw} */
export interface Term {
  fence: string;
  leaderId: string;
}

/** {@link Judge} {@link CarriedCall} */
export interface Held {
  request: WorkerRequest;
  sent: boolean;
}

/** {@link Port} {@link Build} */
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
  /** {@link Refetch} */
  authRefreshTokenLeewaySeconds?: number | undefined;
  convexClientHeader?: string;
  moduleGraphHash: string;
  contractId: string;
  schemaHash: string;
  url: string;
  /** {@link Dialed} */
  offline?: true;
}

// docs/engineering/lexicon.yaml, Identities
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
  /** {@link Instance} */
  compiling?: boolean;
  /** {@link Failover} */
  floor?: string;
  /** {@link Shown} */
  hidden?: true;
  // docs/spec/runtime/kernel.yaml, Acked
  landed?: number;
}

/** {@link Instance} */
export type ProgramImage = Pick<Program, "module">;

/** {@link Port} {@link Receipt} */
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
  // docs/spec/runtime/tabs.yaml, Receipt; docs/spec/runtime/tabs.yaml, Carried
  | { client?: string; id: number; mutationIds: string[]; op: "keep" }
  // docs/spec/runtime/kernel.yaml, Acked
  | { id: number; landed: number; op: "applied" }
  | { id: number; online: boolean; op: "network" }
  // docs/spec/sync/auth/claims.yaml, Shown
  | { id: number; op: "visibility"; visible: boolean }
  | {
      authRequestId: number;
      error?: SerializedError;
      id: number;
      op: "auth";
      token?: string | null;
    }
  // docs/spec/runtime/client.yaml, Signed; docs/spec/runtime/tabs.yaml, Tokens
  | { fresh: boolean; id: number; op: "install"; source: boolean }
  // docs/spec/runtime/client.yaml, Instance
  | { id: number; op: "program"; program?: ProgramImage }
  | { id: number; op: "close" }
  // docs/spec/runtime/tabs.yaml, Leave
  | { id: number; op: "depart" }
  // docs/spec/runtime/client.yaml, Erased
  | { id: number; op: "reset" };

/** {@link Transition} */
export type WatchAnswer =
  | { value: unknown; watchId: number }
  | { patch: WatchPatch; watchId: number }
  | { error: SerializedError; watchId: number };

export type WorkerResponse =
  | { error?: SerializedError; id: number; op: "result"; result?: unknown }
  // docs/spec/fields/base.yaml, Device
  | { landed: number; op: "landed" }
  // docs/spec/queries/watches.yaml, Transition; docs/spec/queries/watches.yaml, Publish
  | { answers: WatchAnswer[]; landed?: number; op: "watches" }
  // docs/spec/queries/watches.yaml, Taken
  | { id: number; op: "taken" }
  // docs/spec/queries/watches.yaml, Transition
  | { frames: WorkerResponse[]; op: "frames" }
  | { op: "span"; span: Span }
  | { frame: WorkerFrame; op: "connection" }
  // docs/spec/runtime/client.yaml, Relayed
  | { op: "owner"; runner?: string }
  // docs/spec/runtime/client.yaml, Signed
  | { authRequestId: number; forceRefreshToken: boolean; op: "auth" }
  // docs/spec/runtime/client.yaml, Signed
  | { op: "identity"; reported: Reported }
  // docs/spec/runtime/tabs.yaml, Leave
  | { op: "leased" }
  | { op: "attached" }
  // docs/spec/runtime/tabs.yaml, Failover
  | { fence: string; op: "fence" }
  // docs/spec/runtime/tabs.yaml, Carried
  | { client: string; op: "attend" }
  | { error: SerializedError; op: "terminal" };

export interface SerializedError {
  embeddedCode?: EmbeddedErrorCode;
  refusal?: AdmissionCode | CapabilityCode | StorageCode;
  /** {@link Port} {@link Denial} */
  data?: ConvexValue;
  message: string;
  name?: string;
  stack?: string;
  /** {@link Port} */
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
  const out = new ApplicationError(error.message, error.name);
  out.stack = error.stack;
  return out;
}

export function encodeResult(id: number, error: unknown): WorkerResponse {
  return error === undefined
    ? { id, op: "result" }
    : { error: serializeError(error), id, op: "result" };
}

export function serializeError(error: unknown): SerializedError {
  if (error instanceof EmbeddedError) {
    return {
      embeddedCode: error.data.code,
      ...(error.data.refusal === undefined ? {} : { refusal: error.data.refusal }),
      ...(error.data.data === undefined ? {} : { data: error.data.data }),
      message: error.message,
      name: error.name,
      stack: error.stack,
    };
  }
  if (error instanceof ConvexError) {
    return {
      convex: true,
      data: error.data,
      message: error.message,
      name: error.name,
      stack: error.stack,
    };
  }
  if (error instanceof ApplicationError || error instanceof RedactedError)
    return { message: error.message, name: error.name, stack: error.stack };
  // docs/spec/errors/codes.yaml, Bridged
  return error instanceof Error
    ? { embeddedCode: "EMBEDDED_RUNTIME", message: error.message, stack: error.stack }
    : { embeddedCode: "EMBEDDED_RUNTIME", message: String(error) };
}
