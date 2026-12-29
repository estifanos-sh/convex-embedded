import type { Invite } from "../storage/invite";
import {
  EMBEDDED_CONNECTION_ERROR_CODES,
  EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  EmbeddedError,
  embeddedFailure,
  errorMessage,
} from "../lib/error";
import type { KeysReport, Logged, Status, Upgrade } from "../storage/call";
import type { Readable } from "../../../../docs/spec/patterns.yaml";
import type { Behind, Tabs } from "../../../../docs/spec/sync/upgrade.yaml";
import type { PeersHead, PeersRoom } from "../storage/call";
import type { PeersFrame } from "../storage/peer";
import type { Checked, Forked, Gated, Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Invited } from "../../../../docs/spec/sync/keys.yaml";
import type {
  Facts,
  Failed,
  Paused,
  Protocol,
  States,
} from "../../../../docs/spec/sync/status.yaml";
import type {
  Console,
  Persisted,
  Presented,
  Reports,
} from "../../../../docs/spec/runtime/client.yaml";
import type { Logs } from "../../../../docs/spec/sync/hosted.yaml";
import type { Signal as Observable } from "../../../../docs/engineering/shape.yaml";

/** {@link Readable} {@link Persisted} */
export type EmbeddedLocalConnectionState =
  | { readonly status: "idle" }
  | { readonly status: "unopened" }
  | { readonly status: "ready"; readonly persisted: boolean }
  | { readonly status: "failed"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/** {@link Readable} {@link States} */
export type EmbeddedReplicationConnectionState =
  | { readonly status: "disabled" }
  | { readonly status: "unopened" }
  | { readonly status: "offline" }
  | { readonly status: "online"; readonly sync: "queued" | "idle" }
  | { readonly status: "blocked"; readonly error: EmbeddedConnectionError }
  | { readonly status: "error"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/** {@link Readable} */
export interface EmbeddedConnectionState {
  readonly local: EmbeddedLocalConnectionState;
  readonly replication: EmbeddedReplicationConnectionState;
  readonly session: SessionState;
  readonly protocol: ProtocolState;
  readonly failure: EmbeddedConnectionError | null;
  readonly paused: PausedState;
}

/** {@link Protocol}, {@link Behind}, {@link Tabs} */
export type ProtocolState = Upgrade | "tabs";

/** {@link Paused} */
export type PausedState = "token" | "identity" | "account" | null;

/** {@link Gated} */
export type PeerRefusal = "contract" | "schema" | "identity" | "limit";

/** {@link Reports} {@link Observed} */
export interface PeersState {
  readonly links: number;
  readonly refused: PeerRefusal | null;
  readonly rooms: readonly PeerRoom[];
}

/** {@link Reports} {@link Observed} {@link Checked} {@link Forked} */
export interface PeerRoom {
  readonly audience: string;
  readonly members: readonly PeerMember[];
  readonly deepest: { readonly user: string; readonly device: string } | null;
  readonly convicted: readonly { readonly user: string; readonly device: string }[];
}

/** {@link Reports} */
export interface PeerMember {
  readonly user: string;
  readonly held: number;
  readonly heard: number;
  readonly via: string | null;
}

/** {@link Gated} */
function decodePeerRefusal(reason: string | undefined): PeerRefusal | null {
  switch (reason) {
    case "contract":
    case "schema":
    case "identity":
    case "limit":
      return reason;
    default:
      return null;
  }
}

/** {@link Reports} */
export function peersState(head: PeersHead, rooms: readonly PeerRoom[]): PeersState {
  return Object.freeze({
    links: head.links,
    refused: decodePeerRefusal(head.refused),
    rooms: Object.freeze(rooms),
  });
}

/** {@link Reports} */
export function peerRoom({ audience, members, deepest, convicted }: PeersRoom): PeerRoom {
  return Object.freeze({
    audience,
    members: Object.freeze(
      members.map(({ user, held, heard, via }) =>
        Object.freeze({ user, held, heard, via: via ?? null }),
      ),
    ),
    deepest: deepest === undefined ? null : Object.freeze({ ...deepest }),
    convicted: Object.freeze(convicted.map((device) => Object.freeze({ ...device }))),
  });
}

/** {@link Readable} {@link Facts} */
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

/** {@link Readable} */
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

/** {@link Readable} {@link Failed} */
export type EmbeddedConnectionErrorCode = (typeof EMBEDDED_CONNECTION_ERROR_CODES)[number];

/** {@link Readable} */
export interface EmbeddedConnectionError {
  readonly code: EmbeddedConnectionErrorCode;
  readonly message: string;
}

/** {@link Console} */
export interface Refused {
  readonly mutationId: string;
  readonly functionName: string;
  readonly code: string;
  readonly message: string;
}

/** {@link Logs} */
export interface Heard {
  readonly provider?: number;
  readonly logged: Logged;
}

/** {@link Console} {@link Readable} */
export interface ConnectionFrame {
  /** {@link Observable} */
  readonly number?: number;
  readonly local?: EmbeddedLocalConnectionState;
  readonly replication?: EmbeddedReplicationConnectionState;
  readonly session?: SessionState;
  readonly protocol?: ProtocolState;
  readonly failure?: EmbeddedConnectionError | null;
  readonly paused?: PausedState;
  readonly refused?: readonly Refused[];
  readonly logs?: readonly Heard[];
  /** {@link Reports} */
  readonly peers?: PeersFrame;
  readonly keys?: KeysReport;
  /** {@link Presented} {@link Invited} */
  readonly invite?: Invite;
}

/** {@link Readable} */
export function failed(error: unknown): ConnectionFrame {
  return { local: { error: connectionError(error, "EMBEDDED_RUNTIME"), status: "failed" } };
}

/** {@link States} */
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

/** {@link Facts} */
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

/** {@link Protocol} */
export function protocolState(status: Status): ProtocolState {
  return status.upgrade;
}

/** {@link Paused} */
export function pausedState(status: Status): PausedState {
  return status.paused ?? null;
}

/** {@link Failed} */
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
  return EMBEDDED_NARROWER_CONNECTION_ERROR_CODES.find((code) => code === error.data.code);
}
