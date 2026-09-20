import { embeddedErrorCode } from "../../lib/error";
import { number, optional, record, shaped, text } from "../../lib/record";
import {
  WorkerCommand,
  WorkerEvent,
  type RuntimeIdentity,
  type SerializedError,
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

// Same trust as workerRequest: a response from a worker of this build.
export function workerResponse(value: unknown): WorkerResponse | undefined {
  const response = record(value);
  return response && typeof response.op === "number" && workerEvents.has(response.op)
    ? (response as WorkerResponse)
    : undefined;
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
const workerEvents = new Set<number>(Object.values(WorkerEvent));
