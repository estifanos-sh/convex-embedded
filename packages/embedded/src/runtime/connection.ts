import {
  EMBEDDED_CONNECTION_ERROR_CODES,
  EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  EmbeddedError,
  errorMessage,
} from "../lib/error";

/**
 * Current state of the device-local runtime and durable store.
 *
 * @remarks `ready` reports whether the opened store is durable or a temporary fallback. `failed`
 * retains the error that prevented local execution from continuing.
 */
export type EmbeddedLocalConnectionState =
  | { readonly status: "idle" }
  | { readonly status: "starting" }
  | { readonly status: "ready"; readonly persistence: "durable" | "temporary" }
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
  | { readonly status: "starting" }
  | { readonly status: "offline" }
  | { readonly status: "online"; readonly sync: "pending" | "idle" }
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
}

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

/**
 * One runtime-produced connection transition. A frame names only the halves that moved; `fence`
 * orders frames that crossed a browser worker boundary and is absent on a local runtime.
 */
export interface ConnectionFrame {
  readonly local?: EmbeddedLocalConnectionState;
  readonly replication?: EmbeddedReplicationConnectionState;
  readonly fence?: ConnectionFence;
}

export interface ConnectionFence {
  readonly leader: string;
  readonly incarnation: string;
  readonly generation: number;
  readonly sequence: number;
}

export type ConnectionListener = (frame: ConnectionFrame) => void;

/** The frame that reports the local runtime failed with `error`. */
export function failed(error: unknown): ConnectionFrame {
  return { local: { error: connectionError(error, "EMBEDDED_RUNTIME"), status: "failed" } };
}

export function connectionError(
  error: unknown,
  fallback: EmbeddedConnectionErrorCode,
  prefix?: string,
): EmbeddedConnectionError {
  const message = prefix === undefined ? errorMessage(error) : `${prefix}: ${errorMessage(error)}`;
  return Object.freeze({ code: connectionErrorCode(error) ?? fallback, message });
}

function narrowerCode(value: string | undefined): EmbeddedConnectionErrorCode | undefined {
  return EMBEDDED_NARROWER_CONNECTION_ERROR_CODES.find((code) => code === value);
}

function connectionErrorCode(error: unknown): EmbeddedConnectionErrorCode | undefined {
  if (error instanceof EmbeddedError) {
    const code = narrowerCode(error.code);
    if (code !== undefined) return code;
  }
  const message = errorMessage(error);
  return narrowerCode(
    /\[convex-embedded:(EMBEDDED_[A-Z_]+)\]/.exec(message)?.[1] ??
      /^(EMBEDDED_[A-Z_]+): /.exec(message)?.[1],
  );
}
