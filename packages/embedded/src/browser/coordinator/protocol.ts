import { embeddedErrorCode } from "../../lib/error";
import { record } from "../../lib/record";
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

const text = (value: unknown): string | undefined =>
  typeof value === "string" ? value : undefined;
const optionalText = (value: unknown): string | undefined =>
  value === undefined ? undefined : text(value);

// Each decoder builds its message from the checked fields, so a frame from another tab of this
// build carries exactly what the message type names.
const controlDecoders: { [Op in ControlOpCode]: (frame: Frame) => Control<Op> | undefined } = {
  [ControlOp.SeekLeader]: (frame) => {
    const runnerId = text(frame.runnerId);
    const identity = runtimeIdentity(frame.identity);
    const scope = text(frame.scope);
    const storagePath = text(frame.storagePath);
    const workerId = text(frame.workerId);
    return runnerId !== undefined &&
      identity !== undefined &&
      scope !== undefined &&
      storagePath !== undefined &&
      workerId !== undefined
      ? {
          runnerId,
          identity,
          op: ControlOp.SeekLeader,
          coordinationId: BrowserCoordinationContractId,
          scope,
          storagePath,
          workerId,
        }
      : undefined;
  },
  [ControlOp.BroadcastLeader]: (frame) => {
    const identity = runtimeIdentity(frame.identity);
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    const leaderId = text(frame.leaderId);
    const scope = text(frame.scope);
    return identity !== undefined &&
      leaderEpoch !== undefined &&
      leaderFence !== undefined &&
      leaderId !== undefined &&
      scope !== undefined
      ? {
          identity,
          leaderEpoch,
          leaderFence,
          leaderId,
          op: ControlOp.BroadcastLeader,
          coordinationId: BrowserCoordinationContractId,
          scope,
        }
      : undefined;
  },
};

const peerDecoders: { [Op in PeerOpCode]: (frame: Frame) => Peer<Op> | undefined } = {
  [PeerOp.Attach]: (frame) => {
    const runnerId = text(frame.runnerId);
    const identity = runtimeIdentity(frame.identity);
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    const remote = frame.remote === undefined ? undefined : remoteInit(frame.remote);
    const scope = text(frame.scope);
    const storagePath = text(frame.storagePath);
    const workerId = text(frame.workerId);
    return runnerId !== undefined &&
      identity !== undefined &&
      leaderEpoch !== undefined &&
      leaderFence !== undefined &&
      (frame.remote === undefined || remote !== undefined) &&
      scope !== undefined &&
      storagePath !== undefined &&
      workerId !== undefined
      ? {
          runnerId,
          identity,
          leaderEpoch,
          leaderFence,
          op: PeerOp.Attach,
          coordinationId: BrowserCoordinationContractId,
          ...(remote === undefined ? {} : { remote }),
          scope,
          storagePath,
          workerId,
        }
      : undefined;
  },
  [PeerOp.Request]: (frame) => {
    const fromWorkerId = text(frame.fromWorkerId);
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    const request = workerRequest(frame.request);
    return fromWorkerId !== undefined &&
      leaderEpoch !== undefined &&
      leaderFence !== undefined &&
      request !== undefined
      ? {
          fromWorkerId,
          leaderEpoch,
          leaderFence,
          op: PeerOp.Request,
          coordinationId: BrowserCoordinationContractId,
          request,
        }
      : undefined;
  },
  [PeerOp.RequestAck]: (frame) => {
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    return leaderEpoch !== undefined &&
      leaderFence !== undefined &&
      typeof frame.requestId === "number"
      ? requestAck(leaderEpoch, leaderFence, frame.requestId)
      : undefined;
  },
  [PeerOp.Attached]: (frame) => {
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    const leaderId = text(frame.leaderId);
    return leaderEpoch !== undefined && leaderFence !== undefined && leaderId !== undefined
      ? {
          leaderEpoch,
          leaderFence,
          leaderId,
          ...(typeof frame.localConfigured === "boolean"
            ? { localConfigured: frame.localConfigured }
            : {}),
          op: PeerOp.Attached,
          coordinationId: BrowserCoordinationContractId,
        }
      : undefined;
  },
  [PeerOp.Rejected]: (frame) => {
    const code = rejectCode(frame.code);
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    const error = serializedError(frame.error);
    return code !== undefined &&
      leaderEpoch !== undefined &&
      leaderFence !== undefined &&
      error !== undefined
      ? {
          code,
          error,
          leaderEpoch,
          leaderFence,
          op: PeerOp.Rejected,
          coordinationId: BrowserCoordinationContractId,
        }
      : undefined;
  },
  [PeerOp.Response]: (frame) => {
    const leaderEpoch = text(frame.leaderEpoch);
    const leaderFence = fence(frame.leaderFence);
    const response = workerResponse(frame.response);
    return leaderEpoch !== undefined && leaderFence !== undefined && response !== undefined
      ? {
          leaderEpoch,
          leaderFence,
          op: PeerOp.Response,
          coordinationId: BrowserCoordinationContractId,
          response,
        }
      : undefined;
  },
};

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
  const candidate = record(value);
  if (candidate === undefined) return undefined;
  const moduleGraphHash = text(candidate.moduleGraphHash);
  const packageVersion = text(candidate.packageVersion);
  const contractId = text(candidate.contractId);
  const schemaHash = text(candidate.schemaHash);
  const storageId = text(candidate.storageId);
  const storageBindingId = text(candidate.storageBindingId);
  const setupGraphHash = optionalText(candidate.setupGraphHash);
  const setupReference = optionalText(candidate.setupReference);
  return moduleGraphHash !== undefined &&
    packageVersion !== undefined &&
    contractId !== undefined &&
    schemaHash !== undefined &&
    storageId !== undefined &&
    storageBindingId !== undefined
    ? {
        moduleGraphHash,
        packageVersion,
        contractId,
        schemaHash,
        ...(setupGraphHash === undefined ? {} : { setupGraphHash }),
        ...(setupReference === undefined ? {} : { setupReference }),
        storageId,
        storageBindingId,
      }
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
  const { authFetchToken, operationTimeoutMs, receiveTimeoutMs } = init;
  const convexClientHeader = optionalText(init.convexClientHeader);
  const moduleGraphHash = text(init.moduleGraphHash);
  const contractId = text(init.contractId);
  const schemaHash = text(init.schemaHash);
  const url = text(init.url);
  return typeof authFetchToken === "boolean" &&
    (init.convexClientHeader === undefined || convexClientHeader !== undefined) &&
    moduleGraphHash !== undefined &&
    (operationTimeoutMs === undefined || typeof operationTimeoutMs === "number") &&
    (receiveTimeoutMs === undefined || typeof receiveTimeoutMs === "number") &&
    contractId !== undefined &&
    schemaHash !== undefined &&
    url !== undefined
    ? {
        authFetchToken,
        ...(convexClientHeader === undefined ? {} : { convexClientHeader }),
        moduleGraphHash,
        ...(operationTimeoutMs === undefined ? {} : { operationTimeoutMs }),
        contractId,
        ...(receiveTimeoutMs === undefined ? {} : { receiveTimeoutMs }),
        schemaHash,
        url,
      }
    : undefined;
}

// Same trust as workerRequest: a response from a worker of this build.
function workerResponse(value: unknown): WorkerResponse | undefined {
  const response = record(value);
  return response && typeof response.op === "number" && workerEvents.has(response.op)
    ? (response as WorkerResponse)
    : undefined;
}

function serializedError(value: unknown): SerializedError | undefined {
  const error = record(value);
  const message = error && text(error.message);
  if (error === undefined || message === undefined) return undefined;
  const embeddedCode = embeddedErrorCode(error.embeddedCode);
  const name = optionalText(error.name);
  const stack = optionalText(error.stack);
  const convex = optionalText(error.convex);
  return {
    ...(embeddedCode === undefined ? {} : { embeddedCode }),
    message,
    ...(name === undefined ? {} : { name }),
    ...(stack === undefined ? {} : { stack }),
    ...(convex === undefined ? {} : { convex }),
  };
}

function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}

const workerCommands = new Set<number>(Object.values(WorkerCommand));
const workerEvents = new Set<number>(Object.values(WorkerEvent));
