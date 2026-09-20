import { EMBEDDED_CONNECTION_ERROR_CODES, embeddedErrorCode } from "../../lib/error";
import { number, optional, record, shaped, text } from "../../lib/record";
import type {
  EmbeddedConnectionError,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
} from "../../runtime/client";
import type { ConnectionFence, ConnectionFrame } from "../../runtime/connection";
import type { AttributeValue, Attributes, Span, SpanEvent } from "../../runtime/trace";
import {
  WorkerCommand,
  WorkerEvent,
  type RuntimeIdentity,
  type SerializedError,
  type WatchPatch,
  type WorkerRequest,
  type WorkerResponse,
} from "../protocol";
import { CURRENT_BROWSER_COORDINATION_CONTRACT_ID } from "./contract";

export type InitRequest = Extract<WorkerRequest, { op: typeof WorkerCommand.Init }>;

export type Timer = ReturnType<typeof globalThis.setTimeout>;

export type BroadcastChannelLike = {
  addEventListener(type: "message", callback: (event: { data: unknown }) => void): void;
  close(): void;
  postMessage(message: unknown): void;
  removeEventListener(type: "message", callback: (event: { data: unknown }) => void): void;
};

export type LockManagerLike = {
  request<T>(name: string, callback: () => T | Promise<T>): Promise<T>;
};

export const ControlOp = {
  SeekLeader: 1,
  BroadcastLeader: 2,
} as const;

export type ControlOpCode = (typeof ControlOp)[keyof typeof ControlOp];

export const PeerOp = {
  Attach: 1,
  Request: 2,
  RequestAck: 3,
  Attached: 4,
  Rejected: 5,
  Response: 6,
} as const;

export type PeerOpCode = (typeof PeerOp)[keyof typeof PeerOp];
export const BrowserCoordinationContractId = CURRENT_BROWSER_COORDINATION_CONTRACT_ID;

export const RejectCode = {
  IdentityMismatch: 1,
  StoragePathMismatch: 2,
  Internal: 3,
  RemoteMismatch: 4,
  DeploymentMismatch: 5,
} as const;

export type RejectCodeValue = (typeof RejectCode)[keyof typeof RejectCode];

export class AttachRejection extends Error {
  constructor(
    readonly code: RejectCodeValue,
    message: string,
    name = "ConvexEmbeddedAttachRejection",
  ) {
    super(message);
    this.name = name;
  }
}

export type ControlMessage =
  | {
      runnerId: string;
      identity: RuntimeIdentity;
      op: typeof ControlOp.SeekLeader;
      coordinationId: typeof BrowserCoordinationContractId;
      scope: string;
      storagePath: string;
      workerId: string;
    }
  | {
      identity: RuntimeIdentity;
      leaderEpoch: string;
      leaderFence: string;
      leaderId: string;
      op: typeof ControlOp.BroadcastLeader;
      coordinationId: typeof BrowserCoordinationContractId;
      scope: string;
    };

export type PeerMessage =
  | {
      runnerId: string;
      identity: RuntimeIdentity;
      leaderEpoch: string;
      leaderFence: string;
      op: typeof PeerOp.Attach;
      coordinationId: typeof BrowserCoordinationContractId;
      remote?: InitRequest["remote"];
      scope: string;
      storagePath: string;
      workerId: string;
    }
  | {
      fromWorkerId: string;
      leaderEpoch: string;
      leaderFence: string;
      op: typeof PeerOp.Request;
      coordinationId: typeof BrowserCoordinationContractId;
      request: WorkerRequest;
    }
  | {
      leaderEpoch: string;
      leaderFence: string;
      op: typeof PeerOp.RequestAck;
      coordinationId: typeof BrowserCoordinationContractId;
      requestId: number;
    }
  | {
      leaderEpoch: string;
      leaderFence: string;
      leaderId: string;
      localConfigured?: boolean;
      op: typeof PeerOp.Attached;
      coordinationId: typeof BrowserCoordinationContractId;
    }
  | {
      code: RejectCodeValue;
      error: SerializedError;
      leaderEpoch: string;
      leaderFence: string;
      op: typeof PeerOp.Rejected;
      coordinationId: typeof BrowserCoordinationContractId;
    }
  | {
      leaderEpoch: string;
      leaderFence: string;
      op: typeof PeerOp.Response;
      coordinationId: typeof BrowserCoordinationContractId;
      response: WorkerResponse;
    };

type Frame = Record<string, unknown>;
type Control<Op extends ControlOpCode> = Extract<ControlMessage, { op: Op }>;
type Peer<Op extends PeerOpCode> = Extract<PeerMessage, { op: Op }>;

// Each decoder builds its message from the checked fields, so a frame from another tab of this
// build carries exactly what the message type names.
const controlDecoders: { [Op in ControlOpCode]: (frame: Frame) => Control<Op> | undefined } = {
  [ControlOp.SeekLeader]: (frame) =>
    shaped({
      runnerId: text(frame.runnerId),
      identity: runtimeIdentity(frame.identity),
      op: ControlOp.SeekLeader,
      coordinationId: BrowserCoordinationContractId,
      scope: text(frame.scope),
      storagePath: text(frame.storagePath),
      workerId: text(frame.workerId),
    }),
  [ControlOp.BroadcastLeader]: (frame) =>
    shaped({
      identity: runtimeIdentity(frame.identity),
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      leaderId: text(frame.leaderId),
      op: ControlOp.BroadcastLeader,
      coordinationId: BrowserCoordinationContractId,
      scope: text(frame.scope),
    }),
};

const peerDecoders: { [Op in PeerOpCode]: (frame: Frame) => Peer<Op> | undefined } = {
  [PeerOp.Attach]: (frame) =>
    shaped({
      runnerId: text(frame.runnerId),
      identity: runtimeIdentity(frame.identity),
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      op: PeerOp.Attach,
      coordinationId: BrowserCoordinationContractId,
      remote: optional(frame.remote, remoteInit),
      scope: text(frame.scope),
      storagePath: text(frame.storagePath),
      workerId: text(frame.workerId),
    }),
  [PeerOp.Request]: (frame) =>
    shaped({
      fromWorkerId: text(frame.fromWorkerId),
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      op: PeerOp.Request,
      coordinationId: BrowserCoordinationContractId,
      request: workerRequest(frame.request),
    }),
  [PeerOp.RequestAck]: (frame) =>
    shaped({
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      op: PeerOp.RequestAck,
      coordinationId: BrowserCoordinationContractId,
      requestId: number(frame.requestId),
    }),
  [PeerOp.Attached]: (frame) =>
    shaped({
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      leaderId: text(frame.leaderId),
      localConfigured: optional(frame.localConfigured, flag),
      op: PeerOp.Attached,
      coordinationId: BrowserCoordinationContractId,
    }),
  [PeerOp.Rejected]: (frame) =>
    shaped({
      code: rejectCode(frame.code),
      error: serializedError(frame.error),
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      op: PeerOp.Rejected,
      coordinationId: BrowserCoordinationContractId,
    }),
  [PeerOp.Response]: (frame) =>
    shaped({
      leaderEpoch: text(frame.leaderEpoch),
      leaderFence: fence(frame.leaderFence),
      op: PeerOp.Response,
      coordinationId: BrowserCoordinationContractId,
      response: workerResponse(frame.response),
    }),
};

const flag = (value: unknown): boolean | undefined =>
  typeof value === "boolean" ? value : undefined;

const rejectCode = (value: unknown): RejectCodeValue | undefined =>
  Object.values(RejectCode).find((code) => code === value);

export function controlChannelName(storageId: string): string {
  return `convex-embedded:storage:${safe(storageId)}:control`;
}

export function storageOwnerLockName(identity: RuntimeIdentity): string {
  return `convex-embedded:storage-owner:${safe(identity.storageId)}`;
}

export function workerChannelName(scope: string, workerId: string): string {
  return `${scope}:worker:${workerId}`;
}

export function workerLockName(scope: string, workerId: string): string {
  return `${scope}:worker:${workerId}`;
}

export function requestAck(
  leaderEpoch: string,
  leaderFence: string,
  requestId: number,
): Extract<PeerMessage, { op: typeof PeerOp.RequestAck }> {
  return {
    leaderEpoch,
    leaderFence,
    op: PeerOp.RequestAck,
    coordinationId: BrowserCoordinationContractId,
    requestId,
  };
}

/** The value as a canonical durable fence, or `undefined`. */
export function fence(value: unknown): string | undefined {
  return typeof value === "string" && /^(0|[1-9][0-9]*)$/.test(value) ? value : undefined;
}

export function compareFence(left: string, right: string): -1 | 0 | 1 {
  if (left.length !== right.length) return left.length < right.length ? -1 : 1;
  if (left === right) return 0;
  return left < right ? -1 : 1;
}

/** The frame as a control message of this coordination contract, or `undefined`. */
export function controlMessage(value: unknown): ControlMessage | undefined {
  const frame = currentFrame(value);
  const op = frame && Object.values(ControlOp).find((code) => code === frame.op);
  return frame && op !== undefined ? controlDecoders[op](frame) : undefined;
}

/** The frame as a peer message of this coordination contract, or `undefined`. */
export function peerMessage(value: unknown): PeerMessage | undefined {
  const frame = currentFrame(value);
  const op = frame && Object.values(PeerOp).find((code) => code === frame.op);
  return frame && op !== undefined ? peerDecoders[op](frame) : undefined;
}

function runtimeIdentity(value: unknown): RuntimeIdentity | undefined {
  const candidate = record(value) ?? {};
  return shaped({
    moduleGraphHash: text(candidate.moduleGraphHash),
    packageVersion: text(candidate.packageVersion),
    contractId: text(candidate.contractId),
    schemaHash: text(candidate.schemaHash),
    setupGraphHash: optional(candidate.setupGraphHash, text),
    setupReference: optional(candidate.setupReference, text),
    storageId: text(candidate.storageId),
    storageBindingId: text(candidate.storageBindingId),
  });
}

/** The frame when it carries this build's coordination id, or `undefined`. */
export function currentFrame(value: unknown): Record<string, unknown> | undefined {
  const frame = record(value);
  return frame && frame.coordinationId === BrowserCoordinationContractId ? frame : undefined;
}

/** The op of a coordination frame from another build of this runtime, or `undefined`. */
export function foreignOp(value: unknown): number | undefined {
  const frame = record(value);
  return frame && typeof frame.op === "number" && currentFrame(frame) === undefined
    ? frame.op
    : undefined;
}

/**
 * The value as a request the page sends the worker, or `undefined`. The frame comes from another
 * tab of this exact build (the coordination id pinned it), so the request's payload is taken as
 * the sender typed it; each handler decodes its own arguments.
 */
export function workerRequest(value: unknown): WorkerRequest | undefined {
  const request = record(value);
  return request &&
    typeof request.id === "number" &&
    typeof request.op === "number" &&
    typeof request.runnerId === "string" &&
    workerCommands.has(request.op)
    ? (request as WorkerRequest)
    : undefined;
}

function remoteInit(value: unknown): NonNullable<InitRequest["remote"]> | undefined {
  const init = record(value);
  if (init === undefined || "clientId" in init) return undefined;
  return shaped({
    authFetchToken: flag(init.authFetchToken),
    convexClientHeader: optional(init.convexClientHeader, text),
    moduleGraphHash: text(init.moduleGraphHash),
    operationTimeoutMs: optional(init.operationTimeoutMs, number),
    contractId: text(init.contractId),
    receiveTimeoutMs: optional(init.receiveTimeoutMs, number),
    schemaHash: text(init.schemaHash),
    url: text(init.url),
  });
}

type Response<Op extends WorkerResponse["op"]> = Extract<WorkerResponse, { op: Op }>;

// A response is decoded field by field: the page trusts the worker's build (the coordination id
// pinned it) but not its memory, so a frame torn by a dying worker decodes to nothing.
const responseDecoders: {
  [Op in WorkerResponse["op"]]: (frame: Frame) => Response<Op> | undefined;
} = {
  [WorkerEvent.Result]: (frame) => {
    const id = number(frame.id);
    const error = optional(frame.error, serializedError);
    if (id === undefined || error === undefined) return undefined;
    return {
      ...(error === null ? {} : { error }),
      id,
      op: WorkerEvent.Result,
      ...("result" in frame ? { result: frame.result } : {}),
    };
  },
  [WorkerEvent.MutationAccepted]: (frame) =>
    shaped({
      id: number(frame.id),
      mutationId: text(frame.mutationId),
      op: WorkerEvent.MutationAccepted,
    }),
  [WorkerEvent.WatchUpdated]: (frame) => {
    const watchId = number(frame.watchId);
    return watchId === undefined
      ? undefined
      : { op: WorkerEvent.WatchUpdated, value: frame.value, watchId };
  },
  [WorkerEvent.WatchPatched]: (frame) =>
    shaped({
      op: WorkerEvent.WatchPatched,
      patch: watchPatch(frame.patch),
      watchId: number(frame.watchId),
    }),
  [WorkerEvent.WatchFailed]: (frame) =>
    shaped({
      error: serializedError(frame.error),
      op: WorkerEvent.WatchFailed,
      watchId: number(frame.watchId),
    }),
  [WorkerEvent.Debug]: (frame) => {
    const phase = text(frame.phase);
    return phase === undefined
      ? undefined
      : { ...("detail" in frame ? { detail: frame.detail } : {}), op: WorkerEvent.Debug, phase };
  },
  [WorkerEvent.Span]: (frame) => shaped({ op: WorkerEvent.Span, span: span(frame.span) }),
  [WorkerEvent.Connection]: (frame) =>
    shaped({ frame: connectionFrame(frame.frame), op: WorkerEvent.Connection }),
  [WorkerEvent.Settled]: (frame) =>
    shaped({ op: WorkerEvent.Settled, rejected: flag(frame.rejected) }),
  [WorkerEvent.AuthTokenRequest]: (frame) =>
    shaped({
      authRequestId: number(frame.authRequestId),
      forceRefreshToken: flag(frame.forceRefreshToken),
      op: WorkerEvent.AuthTokenRequest,
    }),
  [WorkerEvent.Terminal]: (frame) =>
    shaped({ error: serializedError(frame.error), op: WorkerEvent.Terminal }),
};

/** The value as a response from a worker of this build, or `undefined`. */
export function workerResponse(value: unknown): WorkerResponse | undefined {
  const frame = record(value);
  const op = frame && Object.values(WorkerEvent).find((code) => code === frame.op);
  return frame && op !== undefined ? responseDecoders[op](frame) : undefined;
}

function watchPatch(value: unknown): WatchPatch | undefined {
  const patch = record(value) ?? {};
  if (patch.kind !== "arrayRows" || !Array.isArray(patch.changes)) return undefined;
  const changes: WatchPatch["changes"] = [];
  for (const change of patch.changes) {
    const fields = record(change);
    const index = number(fields?.index);
    if (fields === undefined || index === undefined) return undefined;
    changes.push({ index, value: fields.value });
  }
  return shaped({ changes, kind: "arrayRows", length: number(patch.length) });
}

/** The value as a span another runtime published, or `undefined`. */
export function span(value: unknown): Span | undefined {
  const fields = record(value) ?? {};
  return shaped({
    id: text(fields.id),
    parent: optional(fields.parent, text),
    name: text(fields.name),
    start: number(fields.start),
    end: optional(fields.end, number),
    attributes: attributes(fields.attributes),
    events: list(fields.events, spanEvent),
    error: optional(fields.error, text),
  });
}

function spanEvent(value: unknown): SpanEvent | undefined {
  const fields = record(value) ?? {};
  return shaped({
    name: text(fields.name),
    at: number(fields.at),
    attributes: optional(fields.attributes, attributes),
  });
}

function attributes(value: unknown): Attributes | undefined {
  const fields = record(value);
  if (fields === undefined) return undefined;
  const out: Record<string, AttributeValue> = {};
  for (const [key, item] of Object.entries(fields)) {
    if (item === undefined) continue;
    const decoded = attributeValue(item);
    if (decoded === undefined) return undefined;
    out[key] = decoded;
  }
  return out;
}

function attributeValue(value: unknown): AttributeValue | undefined {
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return value;
  }
  if (!Array.isArray(value)) return undefined;
  if (value.every((item) => typeof item === "string")) return value;
  if (value.every((item) => typeof item === "number")) return value;
  if (value.every((item) => typeof item === "boolean")) return value;
  return undefined;
}

/** The value as a connection frame from the worker, or `undefined`. */
export function connectionFrame(value: unknown): ConnectionFrame | undefined {
  const fields = record(value) ?? {};
  return shaped({
    local: optional(fields.local, localState),
    replication: optional(fields.replication, replicationState),
    fence: optional(fields.fence, connectionFence),
  });
}

function connectionFence(value: unknown): ConnectionFence | undefined {
  const fields = record(value) ?? {};
  return shaped({
    leader: fence(fields.leader),
    incarnation: text(fields.incarnation),
    generation: number(fields.generation),
    sequence: number(fields.sequence),
  });
}

function localState(value: unknown): EmbeddedLocalConnectionState | undefined {
  const fields = record(value) ?? {};
  switch (fields.status) {
    case "idle":
    case "starting":
    case "closed":
      return { status: fields.status };
    case "ready":
      return fields.persistence === "durable" || fields.persistence === "temporary"
        ? { persistence: fields.persistence, status: "ready" }
        : undefined;
    case "failed":
      return shaped({ error: connectionError(fields.error), status: "failed" });
    default:
      return undefined;
  }
}

function replicationState(value: unknown): EmbeddedReplicationConnectionState | undefined {
  const fields = record(value) ?? {};
  switch (fields.status) {
    case "disabled":
    case "starting":
    case "offline":
    case "closed":
      return { status: fields.status };
    case "online":
      return fields.sync === "pending" || fields.sync === "idle"
        ? { status: "online", sync: fields.sync }
        : undefined;
    case "blocked":
    case "error":
      return shaped({ error: connectionError(fields.error), status: fields.status });
    default:
      return undefined;
  }
}

function connectionError(value: unknown): EmbeddedConnectionError | undefined {
  const fields = record(value) ?? {};
  return shaped({
    code: EMBEDDED_CONNECTION_ERROR_CODES.find((code) => code === fields.code),
    message: text(fields.message),
  });
}

function list<T>(value: unknown, decode: (item: unknown) => T | undefined): T[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out: T[] = [];
  for (const item of value) {
    const decoded = decode(item);
    if (decoded === undefined) return undefined;
    out.push(decoded);
  }
  return out;
}

function serializedError(value: unknown): SerializedError | undefined {
  const error = record(value) ?? {};
  return shaped({
    embeddedCode: optional(error.embeddedCode, embeddedErrorCode),
    message: text(error.message),
    name: optional(error.name, text),
    stack: optional(error.stack, text),
    convex: optional(error.convex, text),
  });
}

function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}

const workerCommands = new Set<number>(Object.values(WorkerCommand));
