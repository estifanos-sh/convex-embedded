import type { UserIdentity } from "convex/server";
import { ConvexError } from "convex/values";

import { decodeError, encodeError } from "../runtime/codec";
import { EmbeddedError, embeddedError, type EmbeddedErrorCode } from "../lib/error";
import type { ConnectionFrame } from "../runtime/connection";
import type { RunnerDevtoolsRequest } from "../runtime/runner";
import type { Span } from "../runtime/trace";
import type { NativeVisibilityGroup } from "../storage/types";

export type EmbeddedWorker = {
  addEventListener(type: "message", callback: (event: { data: unknown }) => void): void;
  addEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  close?(): void;
  postMessage(message: unknown, transfer?: object[]): void;
  removeEventListener(type: "message", callback: (event: { data: unknown }) => void): void;
  removeEventListener(type: "error" | "messageerror", callback: (event: unknown) => void): void;
  start?(): void;
  terminate?(): void;
};

export type EmbeddedWorkerSource = EmbeddedWorker | (() => EmbeddedWorker);

export const copyNativeVisibilityGroup = (group: NativeVisibilityGroup): NativeVisibilityGroup => ({
  groupId: { bytes: Uint8Array.from(group.groupId.bytes), key: group.groupId.key },
  operationId: { bytes: Uint8Array.from(group.operationId.bytes), key: group.operationId.key },
  update: Uint8Array.from(group.update),
});

export interface RuntimeIdentity {
  moduleGraphHash: string;
  packageVersion: string;
  contractId: string;
  schemaHash: string;
  setupGraphHash?: string;
  setupReference?: string;
  storageId: string;
  storageBindingId: string;
}

export const WorkerCommand = {
  Init: 1,
  Query: 2,
  Mutation: 3,
  WatchStart: 4,
  WatchStop: 5,
  Close: 6,
  Upload: 9,
  Devtools: 10,
  AuthTokenResult: 11,
  Route: 12,
  IdentityRead: 13,
  IdentityWrite: 14,
  RemoteIdentityRead: 15,
  RemoteNetworkWrite: 16,
  StorageOwnerWrite: 17,
  Action: 18,
  DocRead: 19,
  MergeFieldAuthorExecute: 20,
  MergeFieldManifestRead: 23,
  MergeFieldMaterializedRead: 24,
  MergeFieldVisibilityEncode: 25,
  MergeFieldRefusalCount: 26,
  MergeFieldRefusalGet: 27,
  MergeFieldRefusalList: 28,
  MergeFieldRefusalRemove: 29,
  MergeFieldChangeList: 30,
  MergeFieldHasPending: 31,
  TraceListen: 32,
} as const;

export type WorkerCommandCode = (typeof WorkerCommand)[keyof typeof WorkerCommand];

export const WorkerEvent = {
  Result: 1,
  MutationAccepted: 2,
  WatchUpdated: 3,
  WatchFailed: 4,
  Debug: 5,
  Span: 6,
  AuthTokenRequest: 7,
  WatchPatched: 8,
  Terminal: 9,
  Connection: 10,
  Settled: 11,
} as const;

export type WorkerRequest =
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.MergeFieldHasPending;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      id: number;
      listen: boolean;
      op: typeof WorkerCommand.TraceListen;
    }
  | {
      runnerId: string;
      debug?: boolean;
      id: number;
      identity?: RuntimeIdentity;
      op: typeof WorkerCommand.Init;
      setup?: { graphHash: string; reference: string };
      remote?: {
        authFetchToken: boolean;
        convexClientHeader?: string;
        moduleGraphHash: string;
        operationTimeoutMs?: number;
        contractId: string;
        receiveTimeoutMs?: number;
        schemaHash: string;
        url: string;
      };
      storagePath: string;
      storageOwner?: boolean;
    }
  | {
      authRequestId: number;
      runnerId: string;
      error?: SerializedError;
      id: number;
      op: typeof WorkerCommand.AuthTokenResult;
      token?: string | null;
    }
  | {
      args: Record<string, unknown>;
      auth?: UserIdentity | null;
      runnerId: string;
      id: number;
      name: string;
      op: typeof WorkerCommand.Query;
    }
  | {
      args: Record<string, unknown>;
      auth?: UserIdentity | null;
      runnerId: string;
      id: number;
      name: string;
      op: typeof WorkerCommand.Action;
    }
  | {
      args: Record<string, unknown>;
      auth?: UserIdentity | null;
      runnerId: string;
      id: number;
      mutationId: string;
      mutationIsFresh?: boolean;
      name: string;
      op: typeof WorkerCommand.Mutation;
      rngSeed: string;
    }
  | {
      args: Record<string, unknown>;
      runnerId: string;
      id: number;
      kind: "query" | "mutation" | "action";
      name: string;
      op: typeof WorkerCommand.Route;
    }
  | {
      runnerId: string;
      id: number;
      op: typeof WorkerCommand.IdentityRead;
    }
  | {
      runnerId: string;
      id: number;
      identityKey: string;
      op: typeof WorkerCommand.IdentityWrite;
    }
  | {
      runnerId: string;
      id: number;
      op: typeof WorkerCommand.RemoteIdentityRead;
    }
  | {
      runnerId: string;
      id: number;
      online: boolean;
      op: typeof WorkerCommand.RemoteNetworkWrite;
    }
  | {
      runnerId: string;
      id: number;
      op: typeof WorkerCommand.StorageOwnerWrite;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.DocRead;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.MergeFieldRefusalCount;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.MergeFieldRefusalGet;
      rowId: string;
      table: string;
      targetGroupId: { bytes: Uint8Array; key: string };
    }
  | {
      runnerId: string;
      cursor?: string;
      field: string;
      id: number;
      limit: number;
      op: typeof WorkerCommand.MergeFieldRefusalList;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      cursor?: string;
      field: string;
      id: number;
      limit: number;
      op: typeof WorkerCommand.MergeFieldChangeList;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.MergeFieldRefusalRemove;
      rowId: string;
      table: string;
      targetGroupId: { bytes: Uint8Array; key: string };
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      kind: "count" | "doc" | "set" | "text";
      op: typeof WorkerCommand.MergeFieldAuthorExecute;
      plan: string;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.MergeFieldManifestRead;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      op: typeof WorkerCommand.MergeFieldMaterializedRead;
      requestJson: string;
      rowId: string;
      table: string;
    }
  | {
      runnerId: string;
      field: string;
      id: number;
      kind: "count" | "doc" | "set" | "text";
      op: typeof WorkerCommand.MergeFieldVisibilityEncode;
      rowId: string;
      table: string;
      targetGroupId: { bytes: Uint8Array; key: string };
      visible: boolean;
    }
  | {
      bytes: Uint8Array<ArrayBuffer>;
      runnerId: string;
      contentType?: string;
      id: number;
      op: typeof WorkerCommand.Upload;
      url: string;
    }
  | {
      runnerId: string;
      id: number;
      op: typeof WorkerCommand.Devtools;
      request: RunnerDevtoolsRequest;
    }
  | {
      args: Record<string, unknown>;
      auth?: UserIdentity | null;
      runnerId: string;
      id: number;
      name: string;
      op: typeof WorkerCommand.WatchStart;
      watchId: number;
    }
  | {
      runnerId: string;
      id: number;
      op: typeof WorkerCommand.WatchStop;
      watchId: number;
    }
  | {
      runnerId: string;
      id: number;
      op: typeof WorkerCommand.Close;
    };

export type WorkerResponse =
  | {
      error?: SerializedError;
      id: number;
      op: typeof WorkerEvent.Result;
      result?: unknown;
    }
  | {
      id: number;
      mutationId: string;
      op: typeof WorkerEvent.MutationAccepted;
    }
  | {
      op: typeof WorkerEvent.WatchUpdated;
      value: unknown;
      watchId: number;
    }
  | {
      op: typeof WorkerEvent.WatchPatched;
      patch: WatchPatch;
      watchId: number;
    }
  | {
      error: SerializedError;
      op: typeof WorkerEvent.WatchFailed;
      watchId: number;
    }
  | {
      detail?: unknown;
      op: typeof WorkerEvent.Debug;
      phase: string;
    }
  | {
      op: typeof WorkerEvent.Span;
      span: Span;
    }
  | {
      frame: ConnectionFrame;
      op: typeof WorkerEvent.Connection;
    }
  | {
      op: typeof WorkerEvent.Settled;
      /** Whether any settlement in the tick was refused; the page's field handles refresh on it. */
      rejected: boolean;
    }
  | {
      authRequestId: number;
      forceRefreshToken: boolean;
      op: typeof WorkerEvent.AuthTokenRequest;
    }
  | {
      error: SerializedError;
      op: typeof WorkerEvent.Terminal;
    };

export interface SerializedError {
  embeddedCode?: EmbeddedErrorCode;
  message: string;
  name?: string;
  stack?: string;
  convex?: string;
}

export type WatchPatch = {
  changes: Array<{ index: number; value: unknown }>;
  kind: "arrayRows";
  length: number;
};

export function deserializeError(error: SerializedError): Error {
  if (error.convex !== undefined) {
    const out = decodeError(error.convex);
    if (error.stack !== undefined) out.stack = error.stack;
    return out;
  }
  if (error.embeddedCode !== undefined) {
    const out = new EmbeddedError(error.embeddedCode, error.message);
    if (error.stack !== undefined) out.stack = error.stack;
    return out;
  }
  const out = new Error(error.message);
  out.name = error.name ?? "Error";
  out.stack = error.stack;
  return out;
}

export function serializeError(error: unknown): SerializedError {
  if (error instanceof ConvexError) {
    return {
      convex: encodeError(error),
      message: error.message,
      name: error.name,
      stack: error.stack,
    };
  }
  if (error instanceof Error) {
    return {
      embeddedCode: embeddedError(error)?.code,
      message: error.message,
      name: error.name,
      stack: error.stack,
    };
  }
  return { message: String(error) };
}
