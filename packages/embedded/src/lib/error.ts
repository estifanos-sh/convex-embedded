/** @internal */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** @internal */
export function reportListenerError(error: unknown): void {
  if ("reportError" in globalThis && typeof globalThis.reportError === "function") {
    globalThis.reportError(error);
    return;
  }
  queueMicrotask(() => {
    throw error;
  });
}

/**
 * Stable error codes for local runtime, storage, and replication failures.
 *
 * @remarks Applications may branch on these keys. The mapped strings are diagnostic defaults,
 * not stable display copy.
 * @public
 */
export const EMBEDDED_ERROR_CODES = {
  EMBEDDED_NOT_OPEN: "method called before the client was opened",
  EMBEDDED_OPEN_MISMATCH: "open called with a different setup action",
  EMBEDDED_CLOSED: "method called after shutdown began",
  EMBEDDED_OFFLINE: "hosted-only work has no reachable deployment",
  EMBEDDED_DEPENDENCY_FAILED: "required insert, upload, or schedule producer cannot apply",
  EMBEDDED_PROTOCOL_MISMATCH: "client and deployment wire contracts differ",
  EMBEDDED_STORAGE: "local durable storage could not open or commit",
  EMBEDDED_RUNTIME: "the device-local runtime could not start, or has since failed",
  EMBEDDED_REPLICATION: "replication failed while the device-local runtime stayed usable",
  EMBEDDED_DESYNC: "the deployment's disclosed members cannot be resolved by this replica",
  EMBEDDED_UNSUPPORTED: "a local-capable function used a primitive the server cannot reproduce",
} as const;

/**
 * A stable machine-readable code carried by an {@link EmbeddedError}.
 *
 * @remarks Persist or branch on the code, not on an error message.
 * @public
 */
export type EmbeddedErrorCode = keyof typeof EMBEDDED_ERROR_CODES;

/** The error code a marker names, or `undefined`. */
export const embeddedErrorCode = (marker: unknown): EmbeddedErrorCode | undefined =>
  Object.keys(EMBEDDED_ERROR_CODES).find((code): code is EmbeddedErrorCode => code === marker);

export const EMBEDDED_RESIDUAL_ERROR_CODES = [
  "EMBEDDED_RUNTIME",
  "EMBEDDED_REPLICATION",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_NARROWER_CONNECTION_ERROR_CODES = [
  "EMBEDDED_DESYNC",
  "EMBEDDED_PROTOCOL_MISMATCH",
  "EMBEDDED_STORAGE",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_CONNECTION_ERROR_CODES = [
  ...EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  ...EMBEDDED_RESIDUAL_ERROR_CODES,
] as const;

/**
 * Stable settlement reasons for a locally committed mutation.
 *
 * @remarks A settlement reports the authoritative outcome after a local replicated mutation has
 * already committed on the device.
 * @public
 */
export const EMBEDDED_SETTLEMENT_CODES = {
  EMBEDDED_CONFLICT: "a plain point, range, or target witness moved",
  EMBEDDED_REJECTED: "authoritative app code rejected a locally committed mutation",
  EMBEDDED_DIVERGENCE:
    "canonical local and authoritative execution differed; server writes rolled back",
} as const;

/**
 * A stable reason for an authoritative mutation settlement.
 *
 * @remarks Settlement reasons are distinct from local runtime error codes.
 * @public
 */
export type EmbeddedSettlementCode = keyof typeof EMBEDDED_SETTLEMENT_CODES;

/**
 * An error raised by Convex Embedded with a machine-readable {@link EmbeddedErrorCode}.
 *
 * @extends Error
 * @remarks Inspect {@link code} for recovery decisions; `message` is diagnostic text.
 * @public
 */
export class EmbeddedError extends Error {
  readonly code: EmbeddedErrorCode;

  /**
   * Creates an Embedded error.
   *
   * @param code Stable category for application recovery logic.
   * @param message Optional diagnostic text; defaults to the category's mapped message.
   * @param options Native error options such as `cause`.
   */
  constructor(
    code: EmbeddedErrorCode,
    message: string = EMBEDDED_ERROR_CODES[code],
    options?: ErrorOptions,
  ) {
    super(message, options);
    this.name = "ConvexEmbeddedError";
    this.code = code;
  }
}

/** @internal */
export function storageError(error: unknown): Error {
  const message = errorMessage(error);
  const marker = /\[convex-embedded:([A-Z_]+)\]/.exec(message)?.[1];
  const code = embeddedErrorCode(marker);
  if (code !== undefined) return new EmbeddedError(code, message, { cause: error });
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_STORAGE", message);
}

/**
 * The Convex Embedded error a failure is, optionally only when it carries an exact code.
 *
 * @param error Value caught from an Embedded operation.
 * @param code Optional exact code to match.
 * @returns The error when it is an Embedded error matching `code`, else `undefined`.
 */
export function embeddedError(error: unknown, code?: EmbeddedErrorCode): EmbeddedError | undefined {
  return error instanceof EmbeddedError && (code === undefined || error.code === code)
    ? error
    : undefined;
}

/** @internal */
export class EmbeddedClosedError extends EmbeddedError {
  constructor(message = "ConvexEmbeddedClient has already been closed.") {
    super("EMBEDDED_CLOSED", message);
    this.name = "ConvexEmbeddedClosedError";
  }
}

/** @internal */
export class EmbeddedNotOpenError extends EmbeddedError {
  constructor(message = "Call await client.open() before using ConvexEmbeddedClient.") {
    super("EMBEDDED_NOT_OPEN", message);
    this.name = "ConvexEmbeddedNotOpenError";
  }
}

/** @internal */
export class EmbeddedOpenMismatchError extends EmbeddedError {
  constructor(message = "ConvexEmbeddedClient is already opening with a different setup action.") {
    super("EMBEDDED_OPEN_MISMATCH", message);
    this.name = "ConvexEmbeddedOpenMismatchError";
  }
}

/** @internal */
export class EmbeddedOfflineError extends EmbeddedError {
  constructor(message = "This Convex function requires a configured hosted deployment.") {
    super("EMBEDDED_OFFLINE", message);
    this.name = "ConvexEmbeddedOfflineError";
  }
}

/** @internal */
export class EmbeddedHostedDependencyError extends EmbeddedError {
  constructor(
    message = "A local document ID was not mapped to Convex before the operation deadline.",
  ) {
    super("EMBEDDED_DEPENDENCY_FAILED", message);
    this.name = "ConvexEmbeddedHostedDependencyError";
  }
}

/** @internal */
export class EmbeddedUnsupportedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_UNSUPPORTED) {
    super("EMBEDDED_UNSUPPORTED", message);
    this.name = "ConvexEmbeddedUnsupportedError";
  }
}

/** @internal */
export class EmbeddedHostedWriteIndeterminateError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "ConvexEmbeddedHostedWriteIndeterminateError";
  }
}

const REMOTE_DEPLOYMENT_MISMATCH_PREFIX = "remote deployment mismatch:";

/** @internal */
export function remoteDeploymentMismatch(error: unknown): boolean {
  return errorMessage(error).startsWith(REMOTE_DEPLOYMENT_MISMATCH_PREFIX);
}
