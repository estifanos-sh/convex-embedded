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

type Validator = (value: Record<string, unknown>) => boolean;

const controlValidators = new Map<ControlOpCode, Validator>([
  [
    ControlOp.SeekLeader,
    (value) =>
      typeof value.runnerId === "string" &&
      runtimeIdentity(value.identity) !== undefined &&
      typeof value.scope === "string" &&
      typeof value.storagePath === "string" &&
      typeof value.workerId === "string",
  ],
  [
    ControlOp.BroadcastLeader,
    (value) =>
      runtimeIdentity(value.identity) !== undefined &&
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      typeof value.leaderId === "string" &&
      typeof value.scope === "string",
  ],
]);

const peerValidators = new Map<PeerOpCode, Validator>([
  [
    PeerOp.Attach,
    (value) =>
      typeof value.runnerId === "string" &&
      runtimeIdentity(value.identity) !== undefined &&
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      (value.remote === undefined || remoteInit(value.remote) !== undefined) &&
      typeof value.scope === "string" &&
      typeof value.storagePath === "string" &&
      typeof value.workerId === "string",
  ],
  [
    PeerOp.Request,
    (value) =>
      typeof value.fromWorkerId === "string" &&
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      workerRequest(value.request) !== undefined,
  ],
  [
    PeerOp.RequestAck,
    (value) =>
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      typeof value.requestId === "number",
  ],
  [
    PeerOp.Attached,
    (value) =>
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      typeof value.leaderId === "string",
  ],
  [
    PeerOp.Rejected,
    (value) =>
      typeof value.code === "number" &&
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      serializedError(value.error) !== undefined,
  ],
  [
    PeerOp.Response,
    (value) =>
      typeof value.leaderEpoch === "string" &&
      fence(value.leaderFence) !== undefined &&
      workerResponse(value.response) !== undefined,
  ],
]);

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
  return frame && controlValidators.get(frame.op as ControlOpCode)?.(frame)
    ? (frame as unknown as ControlMessage)
    : undefined;
}

/** The frame as a peer message of this coordination contract, or `undefined`. */
export function peerMessage(value: unknown): PeerMessage | undefined {
  const frame = currentFrame(value);
  return frame && peerValidators.get(frame.op as PeerOpCode)?.(frame)
    ? (frame as unknown as PeerMessage)
    : undefined;
}

function runtimeIdentity(value: unknown): RuntimeIdentity | undefined {
  const candidate = record(value);
  return candidate &&
    typeof candidate.moduleGraphHash === "string" &&
    typeof candidate.packageVersion === "string" &&
    typeof candidate.contractId === "string" &&
    typeof candidate.schemaHash === "string" &&
    typeof candidate.storageId === "string" &&
    typeof candidate.storageBindingId === "string"
    ? (candidate as unknown as RuntimeIdentity)
    : undefined;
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

/** The value as a request the page sends the worker, or `undefined`. */
export function workerRequest(value: unknown): WorkerRequest | undefined {
  const request = record(value);
  return request &&
    typeof request.id === "number" &&
    typeof request.op === "number" &&
    typeof request.runnerId === "string" &&
    workerCommands.has(request.op)
    ? (request as unknown as WorkerRequest)
    : undefined;
}

function remoteInit(value: unknown): NonNullable<InitRequest["remote"]> | undefined {
  const init = record(value);
  return init &&
    typeof init.authFetchToken === "boolean" &&
    !("clientId" in init) &&
    (init.convexClientHeader === undefined || typeof init.convexClientHeader === "string") &&
    typeof init.moduleGraphHash === "string" &&
    (init.operationTimeoutMs === undefined || typeof init.operationTimeoutMs === "number") &&
    (init.receiveTimeoutMs === undefined || typeof init.receiveTimeoutMs === "number") &&
    typeof init.contractId === "string" &&
    typeof init.schemaHash === "string" &&
    typeof init.url === "string"
    ? (init as unknown as NonNullable<InitRequest["remote"]>)
    : undefined;
}

function workerResponse(value: unknown): WorkerResponse | undefined {
  const response = record(value);
  return response && typeof response.op === "number" && workerEvents.has(response.op)
    ? (response as unknown as WorkerResponse)
    : undefined;
}

function serializedError(value: unknown): SerializedError | undefined {
  const error = record(value);
  return error && typeof error.message === "string"
    ? (error as unknown as SerializedError)
    : undefined;
}

function record(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : undefined;
}

function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}

const workerCommands = new Set<number>(Object.values(WorkerCommand));
const workerEvents = new Set<number>(Object.values(WorkerEvent));
