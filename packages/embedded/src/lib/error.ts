export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export const EMBEDDED_ERROR_CODES = {
  EMBEDDED_NOT_OPEN: "method called before the client was opened",
  EMBEDDED_OPEN_MISMATCH: "open called with a different setup action",
  EMBEDDED_CLOSED: "method called after shutdown began",
  EMBEDDED_OFFLINE: "hosted-only work has no reachable deployment",
  EMBEDDED_DEPENDENCY_FAILED: "required insert, upload, or schedule producer cannot apply",
  EMBEDDED_CLIENT_RETIRED:
    "client incarnation was retired; rotate ID, retain pending work, and establish fresh pull state",
  EMBEDDED_PROTOCOL_MISMATCH: "client and deployment wire contracts differ",
  EMBEDDED_STORAGE: "local durable storage could not open or commit",
  EMBEDDED_RUNTIME: "the device-local runtime could not start, or has since failed",
  EMBEDDED_REPLICATION: "replication failed while the device-local runtime stayed usable",
  EMBEDDED_PRE_BASELINE_STORE:
    "the existing store predates the supported migration baseline and was preserved",
  EMBEDDED_DESYNC: "the deployment's disclosed members cannot be resolved by this replica",
  EMBEDDED_UNSUPPORTED: "a local-capable function used a primitive the server cannot reproduce",
} as const;

export type EmbeddedErrorCode = keyof typeof EMBEDDED_ERROR_CODES;

export const EMBEDDED_RESIDUAL_ERROR_CODES = [
  "EMBEDDED_RUNTIME",
  "EMBEDDED_REPLICATION",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_NARROWER_CONNECTION_ERROR_CODES = [
  "EMBEDDED_CLIENT_RETIRED",
  "EMBEDDED_DESYNC",
  "EMBEDDED_PRE_BASELINE_STORE",
  "EMBEDDED_PROTOCOL_MISMATCH",
  "EMBEDDED_STORAGE",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_CONNECTION_ERROR_CODES = [
  ...EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  ...EMBEDDED_RESIDUAL_ERROR_CODES,
] as const;

export const EMBEDDED_SETTLEMENT_CODES = {
  EMBEDDED_CONFLICT: "a plain point, range, or target witness moved",
  EMBEDDED_REJECTED: "authoritative app code rejected a locally committed mutation",
  EMBEDDED_DIVERGENCE:
    "normalized local and authoritative execution differed; server writes rolled back",
} as const;

export type EmbeddedSettlementCode = keyof typeof EMBEDDED_SETTLEMENT_CODES;

export class EmbeddedError extends Error {
  readonly code: EmbeddedErrorCode;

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

export function normalizeStorageError(error: unknown): Error {
  const message = errorMessage(error);
  const marker = /\[convex-embedded:([A-Z_]+)\]/.exec(message)?.[1];
  if (marker !== undefined && marker in EMBEDDED_ERROR_CODES) {
    return new EmbeddedError(marker as EmbeddedErrorCode, message, { cause: error });
  }
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_STORAGE", message);
}

export function isEmbeddedError(error: unknown, code?: EmbeddedErrorCode): error is EmbeddedError {
  return error instanceof EmbeddedError && (code === undefined || error.code === code);
}

export class EmbeddedClosedError extends EmbeddedError {
  constructor(message = "ConvexEmbeddedClient has already been closed.") {
    super("EMBEDDED_CLOSED", message);
    this.name = "ConvexEmbeddedClosedError";
  }
}

export class EmbeddedNotOpenError extends EmbeddedError {
  constructor(message = "Call await client.open() before using ConvexEmbeddedClient.") {
    super("EMBEDDED_NOT_OPEN", message);
    this.name = "ConvexEmbeddedNotOpenError";
  }
}

export class EmbeddedOpenMismatchError extends EmbeddedError {
  constructor(message = "ConvexEmbeddedClient is already opening with a different setup action.") {
    super("EMBEDDED_OPEN_MISMATCH", message);
    this.name = "ConvexEmbeddedOpenMismatchError";
  }
}

export class EmbeddedOfflineError extends EmbeddedError {
  constructor(message = "This Convex function requires a configured hosted deployment.") {
    super("EMBEDDED_OFFLINE", message);
    this.name = "ConvexEmbeddedOfflineError";
  }
}

export class EmbeddedHostedDependencyError extends EmbeddedError {
  constructor(
    message = "A local document ID was not mapped to Convex before the operation deadline.",
  ) {
    super("EMBEDDED_DEPENDENCY_FAILED", message);
    this.name = "ConvexEmbeddedHostedDependencyError";
  }
}

export class EmbeddedClientRetiredError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_CLIENT_RETIRED) {
    super("EMBEDDED_CLIENT_RETIRED", message);
    this.name = "ConvexEmbeddedClientRetiredError";
  }
}

export class EmbeddedUnsupportedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_UNSUPPORTED) {
    super("EMBEDDED_UNSUPPORTED", message);
    this.name = "ConvexEmbeddedUnsupportedError";
  }
}

export class EmbeddedHostedWriteIndeterminateError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "ConvexEmbeddedHostedWriteIndeterminateError";
  }
}
