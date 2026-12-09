import type { Invite } from "../storage/invite";
import {
  EMBEDDED_CONNECTION_ERROR_CODES,
  EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  EmbeddedError,
  embeddedFailure,
  errorMessage,
} from "../lib/error";
import type { KeysReport, Logged, Status } from "../storage/call";
import type { Peers, Shared } from "../storage/peer";
import type { Checked, Forked, Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type { Facts, Failed, Protocol } from "../../../../docs/spec/sync/status.yaml";

/**
 * Current state of the device-local runtime and durable store.
 *
 * @remarks `failed` retains the error that prevented local execution from continuing.
 */
export type EmbeddedLocalConnectionState =
  | { readonly status: "idle" }
  | { readonly status: "unopened" }
  | { readonly status: "ready" }
  | { readonly status: "failed"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/**
 * Current state of replication with the optional hosted deployment.
 *
 * @remarks `online` distinguishes pending local replication from an idle frontier. `blocked`
 * means the runtime cannot safely continue replication until the reported cause is resolved.
 */
export type EmbeddedReplicationConnectionState =
  | { readonly status: "disabled" }
  | { readonly status: "unopened" }
  | { readonly status: "offline" }
  | { readonly status: "online"; readonly sync: "queued" | "idle" }
  | { readonly status: "blocked"; readonly error: EmbeddedConnectionError }
  | { readonly status: "error"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/**
 * A snapshot of local-runtime and hosted-replication connectivity.
 *
 * @remarks The local and replication state machines are independent: local work can remain
 * available while hosted replication is offline or has a recoverable error.
 */
export interface EmbeddedConnectionState {
  readonly local: EmbeddedLocalConnectionState;
  readonly replication: EmbeddedReplicationConnectionState;
  readonly session: SessionState;
  readonly protocol: ProtocolState;
  readonly failure: EmbeddedConnectionError | null;
}

/** Whether the deployment speaks this build's wire contract ({@link Protocol}). */
export type ProtocolState = "current" | "mismatched";

/**
 * A room this device is seated in ({@link Observed}): its audience row's id, and each member
 * account but this device alone, by the user id its verified keyring log names, never the
 * deployment's word; `deepest`, the device the room's unheld reference of greatest depth blames
 * ({@link Checked}), evidence and never proof, `null` while none is held; and `convicted`, each
 * device a fork proof this device holds convicts ({@link Forked}). A device is named by its user
 * and its key, as `keys.devices()` lists it.
 */
export interface PeerRoom {
  readonly audience: string;
  readonly members: readonly PeerMember[];
  readonly deepest: { readonly user: string; readonly device: string } | null;
  readonly convicted: readonly { readonly user: string; readonly device: string }[];
}

/**
 * How far a member's edits have reached this device: the turns of its devices this device holds
 * and those it has heard of, and `via`, the user whose device carries them to this one (the member
 * itself when linked directly), `null` while no link does.
 */
export interface PeerMember {
  readonly user: string;
  readonly held: number;
  readonly heard: number;
  readonly via: string | null;
}

/** The public rooms of the core's `peers` report. */
export function peerRooms(report: Peers): readonly PeerRoom[] {
  return Object.freeze(
    report.rooms.map(({ audience, members, deepest, convicted }) =>
      Object.freeze({
        audience,
        members: Object.freeze(
          members.map(({ user, held, heard, via }) =>
            Object.freeze({ user, held, heard, via: via ?? null }),
          ),
        ),
        deepest: deepest === undefined ? null : Object.freeze({ ...deepest }),
        convicted: Object.freeze(convicted.map((device) => Object.freeze({ ...device }))),
      }),
    ),
  );
}

/**
 * Convex's `ConnectionState` facts of the replication session, as the core reports them
 * (`BaseConvexClient.connectionState`, {@link Facts}): the oldest request's wall time
 * in milliseconds, or `null` with none in flight.
 */
export interface SessionState {
  readonly hasInflightRequests: boolean;
  readonly isWebSocketConnected: boolean;
  readonly timeOfOldestInflightRequest: number | null;
  readonly hasEverConnected: boolean;
  readonly connectionCount: number;
  readonly connectionRetries: number;
  readonly inflightMutations: number;
  readonly inflightActions: number;
}

/** The session before the core first reports one: nothing connected, nothing in flight. */
export const IDLE_SESSION: SessionState = Object.freeze({
  hasInflightRequests: false,
  isWebSocketConnected: false,
  timeOfOldestInflightRequest: null,
  hasEverConnected: false,
  connectionCount: 0,
  connectionRetries: 0,
  inflightMutations: 0,
  inflightActions: 0,
});

/** Error codes that can place a connection state in `failed`, `blocked`, or `error`. */
export type EmbeddedConnectionErrorCode = (typeof EMBEDDED_CONNECTION_ERROR_CODES)[number];

/**
 * Failure details attached to a connection state.
 *
 * @remarks `code` is suitable for recovery decisions. `message` is diagnostic context and should
 * not be used as a stable programmatic contract.
 */
export interface EmbeddedConnectionError {
  readonly code: EmbeddedConnectionErrorCode;
  readonly message: string;
}

/** A replicated write the deployment settled without applying it, kept as a `rejected` revision. */
export interface Refused {
  readonly mutationId: string;
  readonly functionName: string;
  readonly code: string;
  readonly message: string;
}

/** The console output of a deployment answer, and the provider whose call it answers. */
export interface Heard {
  readonly provider?: number;
  readonly logged: Logged;
}

/**
 * One runtime-produced connection transition; a frame names only the halves that moved, and the
 * writes a turn settled refused, which every client logs as Convex's logs a failed mutation, and
 * the console output of the deployment's answers, which every client prints as Convex's does.
 */
export interface ConnectionFrame {
  readonly local?: EmbeddedLocalConnectionState;
  readonly replication?: EmbeddedReplicationConnectionState;
  readonly session?: SessionState;
  readonly protocol?: ProtocolState;
  readonly failure?: EmbeddedConnectionError | null;
  readonly refused?: readonly Refused[];
  readonly logs?: readonly Heard[];
  readonly shared?: Shared;
  /** The observed reports, framed alone and only while a reader observes them ({@link Observed}). */
  readonly peers?: Peers;
  readonly keys?: KeysReport;
  /** An invite's share the core handed the host, framed once to every client ({@link Invited}). */
  readonly invite?: Invite;
}

/** The frame that reports the local runtime failed with `error`. */
export function failed(error: unknown): ConnectionFrame {
  return { local: { error: connectionError(error, "EMBEDDED_RUNTIME"), status: "failed" } };
}

/** The replication state the core's `status` reports, which every host shows as it is. */
export function replicationState(status: Status): EmbeddedReplicationConnectionState {
  switch (status.phase) {
    case "online":
      return { status: "online", sync: status.queued ? "queued" : "idle" };
    case "error":
      return {
        status: "error",
        error: connectionError(
          status.failure === undefined
            ? "Remote replication failed."
            : embeddedFailure(status.failure),
          "EMBEDDED_REPLICATION",
        ),
      };
    case "unopened":
    case "offline":
    case "closed":
      return { status: status.phase };
  }
}

/** The session facts the core's `status` reports. */
export function sessionState(status: Status): SessionState {
  return Object.freeze({
    hasInflightRequests: status.hasInflightRequests,
    isWebSocketConnected: status.isWebSocketConnected,
    timeOfOldestInflightRequest: status.timeOfOldestInflightRequest ?? null,
    hasEverConnected: status.hasEverConnected,
    connectionCount: status.connectionCount,
    connectionRetries: status.connectionRetries,
    inflightMutations: status.inflightMutations,
    inflightActions: status.inflightActions,
  });
}

/** The deployment's {@link ProtocolState} the core's `status` reports. */
export function protocolState(status: Status): ProtocolState {
  return status.mismatched ? "mismatched" : "current";
}

/** The failure replication ended by, until the event that clears it ({@link Failed}); a code the
 * core narrows to none of the connection's is an invariant of the failure alone, never of the
 * status beside it. */
export function failureState(status: Status): EmbeddedConnectionError | null {
  const { ended } = status;
  if (ended === undefined) return null;
  const code = EMBEDDED_CONNECTION_ERROR_CODES.find((candidate) => candidate === ended.code);
  return Object.freeze(
    code === undefined
      ? {
          code: "EMBEDDED_INVARIANT",
          message: `The core ended replication by ${String(ended.code)}: ${ended.message}`,
        }
      : { code, message: ended.message },
  );
}

export function connectionError(
  error: unknown,
  fallback: EmbeddedConnectionErrorCode,
  prefix?: string,
): EmbeddedConnectionError {
  const message = prefix === undefined ? errorMessage(error) : `${prefix}: ${errorMessage(error)}`;
  return Object.freeze({ code: connectionErrorCode(error) ?? fallback, message });
}

function connectionErrorCode(error: unknown): EmbeddedConnectionErrorCode | undefined {
  if (!(error instanceof EmbeddedError)) return undefined;
  return EMBEDDED_NARROWER_CONNECTION_ERROR_CODES.find((code) => code === error.code);
}
