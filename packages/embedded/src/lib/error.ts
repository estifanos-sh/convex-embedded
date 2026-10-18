import { ConvexError, type Value } from "convex/values";

import {
  ADMISSION_CODES,
  CAPABILITY_CODES,
  type AdmissionCode,
  type CapabilityCode,
} from "./refusal";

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
  EMBEDDED_CLOSED: "method called after shutdown began",
  EMBEDDED_OFFLINE: "hosted-only work has no reachable deployment",
  EMBEDDED_DEPENDENCY_FAILED: "required insert, upload, or schedule producer cannot apply",
  EMBEDDED_PROTOCOL_MISMATCH: "client and deployment wire contracts differ",
  EMBEDDED_STORAGE: "local durable storage could not open or commit",
  EMBEDDED_COMMIT_INDETERMINATE: "local commit outcome requires reopening and mutation-id recovery",
  EMBEDDED_STORE_ENDED:
    "the local store instance ended after a durable sync failed or a store job panicked, and must reopen",
  EMBEDDED_STORE_INCOMPATIBLE:
    "the local store was written by another layout; it was preserved and opens only after a reset",
  EMBEDDED_RUNTIME: "the device-local runtime could not start, or has since failed",
  EMBEDDED_REPLICATION: "replication failed while the device-local runtime stayed usable",
  EMBEDDED_DESYNC: "the deployment's disclosed members cannot be resolved by this replica",
  EMBEDDED_UNSUPPORTED: "a local-capable function used a primitive the server cannot reproduce",
  EMBEDDED_FIELD_PENDING:
    "a collaborative field's state has not reached this device; it is read or written once it has",
  EMBEDDED_INVALID_ARGUMENT: "a caller passed input the called API does not accept",
  EMBEDDED_INVARIANT: "an internal engine or binding assumption broke; this is a bug",
  EMBEDDED_DEFINITION: "a schema or function definition is invalid, or could not be bundled",
  EMBEDDED_REJECTED: "the application's own handler refused the write on the deployment",
  EMBEDDED_INADMISSIBLE: "the write crossed a bound, which its refusal names",
  EMBEDDED_REPLAY_RECLAIMED: "the deployment already settled and reclaimed the write",
  EMBEDDED_HOSTED_INDETERMINATE:
    "a hosted write returned no definitive result; the deployment may have committed it",
} as const;

/**
 * A stable machine-readable code carried by an {@link EmbeddedError}.
 *
 * @remarks Persist or branch on the code, not on an error message.
 * @public
 */
export type EmbeddedErrorCode = keyof typeof EMBEDDED_ERROR_CODES;

/** The error code a marker names, or `undefined`. */
const embeddedErrorCode = (marker: unknown): EmbeddedErrorCode | undefined =>
  Object.keys(EMBEDDED_ERROR_CODES).find((code): code is EmbeddedErrorCode => code === marker);

export const EMBEDDED_RESIDUAL_ERROR_CODES = [
  "EMBEDDED_RUNTIME",
  "EMBEDDED_REPLICATION",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_NARROWER_CONNECTION_ERROR_CODES = [
  "EMBEDDED_COMMIT_INDETERMINATE",
  "EMBEDDED_STORE_ENDED",
  "EMBEDDED_STORE_INCOMPATIBLE",
  "EMBEDDED_DESYNC",
  "EMBEDDED_PROTOCOL_MISMATCH",
  "EMBEDDED_STORAGE",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_CONNECTION_ERROR_CODES = [
  ...EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  ...EMBEDDED_RESIDUAL_ERROR_CODES,
] as const;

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
   * The bound an `EMBEDDED_INADMISSIBLE` write crossed, or why an `EMBEDDED_INVALID_ARGUMENT` read
   * refused its capability: the same code the deployment's `ConvexError` carries as
   * `data.refusal`; absent for every other error.
   */
  readonly refusal?: AdmissionCode | CapabilityCode;
  /**
   * The `ConvexError` data the application's handler threw when the deployment refused an
   * `EMBEDDED_REJECTED` write, as a Convex client reads it from `ConvexError.data`; absent when the
   * handler threw any other error, which Convex redacts, and for every other code.
   */
  readonly data?: Value;

  /**
   * Creates an Embedded error.
   *
   * @param code Stable category for application recovery logic.
   * @param message Optional diagnostic text; defaults to the category's mapped message.
   * @param options Native error options such as `cause`, the `refusal` an inadmissible write or
   * a refused capability names, and a rejected write's `ConvexError` `data`.
   */
  constructor(
    code: EmbeddedErrorCode,
    message: string = EMBEDDED_ERROR_CODES[code],
    options?: ErrorOptions & { refusal?: AdmissionCode | CapabilityCode; data?: Value },
  ) {
    super(message, options);
    this.name = "ConvexEmbeddedError";
    this.code = code;
    if (options?.refusal !== undefined) this.refusal = options.refusal;
    if (options !== undefined && "data" in options) this.data = options.data;
  }
}

/** @internal */
export function storageError(error: unknown): Error {
  const message = errorMessage(error);
  const marked = /\[convex-embedded:([A-Z_]+)(:convex)?\] ?/.exec(message);
  const marker = marked?.[1];
  // A refusal in Convex's words reaches the caller as Convex words it.
  if (marked?.[2] !== undefined && marker === "EMBEDDED_INVALID_ARGUMENT")
    return new EmbeddedInvalidArgumentError(message.slice(marked.index + marked[0].length));
  // The store refused a write by the one vocabulary both sides share: it surfaces with the refusal
  // the deployment's `ConvexError` carries, so a caller branches on one code wherever it ran.
  // An admission refusal names its bound after its code, in the words the deployment uses.
  const refused = /refused (\w+)(?:: ([\s\S]+))?$/.exec(message);
  const named = refused?.[1];
  const refusal = ADMISSION_CODES.find((known) => known === named);
  if (marker === "EMBEDDED_INADMISSIBLE" && refusal !== undefined)
    return new EmbeddedInadmissibleError(refusal, {
      cause: error,
      ...(refused?.[2] === undefined ? {} : { message: refused[2] }),
    });
  const capability = CAPABILITY_CODES.find((known) => known === named);
  if (marker === "EMBEDDED_INVALID_ARGUMENT" && capability !== undefined)
    return new EmbeddedError("EMBEDDED_INVALID_ARGUMENT", message, {
      cause: error,
      refusal: capability,
    });
  const code = embeddedErrorCode(marker);
  if (code === "EMBEDDED_COMMIT_INDETERMINATE") {
    return new IndeterminateMutationError(message, { cause: error });
  }
  if (code === "EMBEDDED_STORE_ENDED") return new StoreEndedError(message, { cause: error });
  if (code !== undefined) return new EmbeddedError(code, message, { cause: error });
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_STORAGE", message);
}

/**
 * The error a query's page reads as on its watch when the deployment typed its refusal: its code,
 * the refusal it names and its text (a run past Convex's limits, `EMBEDDED_INADMISSIBLE`
 * `limitExceeded` in Convex's words); `undefined` for a code this package does not know.
 *
 * @internal
 */
export function decodeRefusal(
  code: string | undefined,
  message: string,
  refusal: string | undefined,
): EmbeddedError | undefined {
  const typed = embeddedErrorCode(code);
  if (typed === undefined) return undefined;
  const named = [...ADMISSION_CODES, ...CAPABILITY_CODES].find((known) => known === refusal);
  return new EmbeddedError(typed, message, named === undefined ? undefined : { refusal: named });
}

/**
 * The error a query's watch throws when the deployment refused its page with an application's
 * `ConvexError`: the one convex-js's client throws for the hosted query's failure
 * (`createHybridErrorStacktrace`, `forwardData`), its redacted `message` behind the query's path
 * and its `data` as the handler threw it.
 *
 * @internal
 */
export function hostedQueryError(path: string, message: string, data: Value): ConvexError<Value> {
  const error = new ConvexError<Value>(`[CONVEX Q(${path})] ${message}\n  Called by client`);
  error.data = data;
  return error;
}

/** @internal */
export class IndeterminateMutationError extends EmbeddedError {
  constructor(
    message = "Mutation was accepted but its final result is indeterminate.",
    options?: ErrorOptions,
  ) {
    super("EMBEDDED_COMMIT_INDETERMINATE", message, options);
    this.name = "ConvexEmbeddedMutationIndeterminateError";
  }
}

/**
 * A call on a store instance that a failed durable sync ended. The runtime reopens the same
 * storage; the call itself did nothing and may be issued again.
 *
 * @internal
 */
export class StoreEndedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_STORE_ENDED, options?: ErrorOptions) {
    super("EMBEDDED_STORE_ENDED", message, options);
    this.name = "ConvexEmbeddedStoreEndedError";
  }
}

/**
 * This browsing context offers no durable storage the store can use; `check` names what it lacks.
 *
 * @internal
 */
export class StorageUnavailableError extends EmbeddedError {
  constructor(
    readonly check: "opfs-missing" | "opfs-refused" | "sync-access-missing",
    message: string,
    options?: ErrorOptions,
  ) {
    super("EMBEDDED_STORAGE", message, options);
    this.name = "ConvexEmbeddedStorageUnavailableError";
  }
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
export class EmbeddedOfflineError extends EmbeddedError {
  constructor(message = "This Convex function requires a configured hosted deployment.") {
    super("EMBEDDED_OFFLINE", message);
    this.name = "ConvexEmbeddedOfflineError";
  }
}

/** @internal */
export class EmbeddedHostedDependencyError extends EmbeddedError {
  constructor() {
    super(
      "EMBEDDED_DEPENDENCY_FAILED",
      "A local ID will never map to Convex: no pending insert or upload names it.",
    );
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

/**
 * Input a developer passed that the called API does not accept: a missing document, an ID of
 * another table, a system field written, a value its validator refuses, a malformed plan.
 *
 * @remarks Where Convex answers the same input with a documented error, the message keeps
 * Convex's text.
 * @internal
 */
export class EmbeddedInvalidArgumentError extends EmbeddedError {
  constructor(message: string) {
    super("EMBEDDED_INVALID_ARGUMENT", message);
    this.name = "ConvexEmbeddedInvalidArgumentError";
  }
}

/**
 * A write refused by a bound it crossed, named by the one refusal vocabulary both sides share: the
 * device's form of the deployment's `ConvexError` with `{ code: "EMBEDDED_INADMISSIBLE", refusal }`.
 *
 * @internal
 */
export class EmbeddedInadmissibleError extends EmbeddedError {
  declare readonly refusal: AdmissionCode;

  /** `options.message` is the deployment's own text for a refusal it names, such as a limit's. */
  constructor(refusal: AdmissionCode, options?: ErrorOptions & { message?: string }) {
    const { message = `the write was refused: ${refusal}`, ...rest } = options ?? {};
    super("EMBEDDED_INADMISSIBLE", message, { ...rest, refusal });
    this.name = "ConvexEmbeddedInadmissibleError";
  }
}

/**
 * A broken engine or binding assumption no caller can reach; its message names what broke.
 *
 * @internal
 */
export class EmbeddedInvariantError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    super("EMBEDDED_INVARIANT", message, options);
    this.name = "ConvexEmbeddedInvariantError";
  }
}

/**
 * A read of a page an engine tree holds unloaded: the deployment's signal to load the page `need`
 * names (`sequence/v2/store.ts` `Need.decode`) and place again. Uncaught, it is an invariant.
 */
export class EmbeddedUnloadedError extends EmbeddedInvariantError {
  readonly need: object;

  constructor(need: object) {
    // The deployment's placement throws one per page it loads and then runs again: capturing a
    // stack for each was a tenth of a placement's time, and the signal is never read for one.
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 0;
    super("sequence: a read of a page the tree has not loaded");
    Error.stackTraceLimit = limit;
    this.need = need;
  }
}

/**
 * A schema definition the runtime cannot use, or an application the bundler cannot build.
 *
 * @internal
 */
export class EmbeddedDefinitionError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    super("EMBEDDED_DEFINITION", message, options);
    this.name = "ConvexEmbeddedDefinitionError";
  }
}

/**
 * The error deployment code throws: Convex forwards a `ConvexError`'s data to the caller, and
 * redacts any other error, so the code crosses the wire only this way.
 *
 * @internal
 */
export function hostedError(
  code: EmbeddedErrorCode,
  message: string,
): ConvexError<{ code: EmbeddedErrorCode; message: string }> {
  return new ConvexError({ code, message });
}

/**
 * The `ConvexError` deployment code throws for a capability a sequenced read refused.
 *
 * @internal
 */
export function capabilityRefused(
  refusal: CapabilityCode,
  message: string,
): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; refusal: CapabilityCode }> {
  return new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message, refusal });
}

/**
 * The `ConvexError` deployment code throws for a write past a bound, as the device refuses it.
 *
 * @internal
 */
export function inadmissible(
  refusal: AdmissionCode,
): ConvexError<{ code: "EMBEDDED_INADMISSIBLE"; refusal: AdmissionCode }> {
  return new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal });
}

/**
 * The `ConvexError` deployment code throws for a device-shaped error: a refused write or capability
 * keeps its refusal, as the deployment's own answer carries it.
 *
 * @internal
 */
export function hostedFailure(error: EmbeddedError): ConvexError<Record<string, string>> {
  const admission = ADMISSION_CODES.find((known) => known === error.refusal);
  if (error.code === "EMBEDDED_INADMISSIBLE" && admission !== undefined)
    return inadmissible(admission);
  const capability = CAPABILITY_CODES.find((known) => known === error.refusal);
  if (error.code === "EMBEDDED_INVALID_ARGUMENT" && capability !== undefined)
    return capabilityRefused(capability, error.message);
  return hostedError(error.code, error.message);
}

/**
 * An error a nested run already redacted, rethrown to its caller, which redacts it no further.
 *
 * @internal
 */
export class RedactedError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "Error";
  }
}

/**
 * What a client may read of an error deployment code caught from an application handler, as
 * Convex's production redaction gives it (convex-backend `application/src/redaction.rs`,
 * `RedactedJsError::into_error_payload`): the message is `Server Error` behind the request's id
 * where the function can read one, whatever was thrown, since production blocks logging for
 * every error alike; a `ConvexError` alone also keeps its `data`, which Convex sends its client
 * apart as `errorData`, and an `EmbeddedError` is ours and keeps the data of the `ConvexError`
 * it is hosted as. The error goes whole to the deployment's log. A function cannot learn whether
 * its deployment redacts (the backend decides per request, by deployment and caller), so every
 * deployment redacts.
 *
 * @internal
 */
export function redacted(
  error: unknown,
  requestId?: string,
): { readonly message: string; readonly data?: Value } {
  if (error instanceof RedactedError) return { message: error.message };
  console.error(error);
  const message =
    requestId === undefined ? "Server Error" : `[Request ID: ${requestId}] Server Error`;
  if (error instanceof ConvexError) return { message, data: error.data };
  if (error instanceof EmbeddedError) return { message, data: hostedFailure(error).data };
  return { message };
}

/** The closed code a deployment settled a local write with instead of applying it. */
export type MutationRejection =
  | "EMBEDDED_REPLAY_RECLAIMED"
  | "EMBEDDED_INADMISSIBLE"
  | "EMBEDDED_REJECTED";

/** @internal */
export class MutationRejectedError extends EmbeddedError {
  declare readonly code: MutationRejection;

  /**
   * @param recorded The settlement the store kept: its code, and after a colon an inadmissible
   * append's refusal.
   * @param data The `ConvexError` data the settlement carried, when the handler threw one.
   */
  constructor(mutationId: string, recorded: string | undefined, data?: Value) {
    const [code, named] = (recorded ?? "").split(":");
    const rejection: MutationRejection =
      code === "EMBEDDED_REPLAY_RECLAIMED" || code === "EMBEDDED_INADMISSIBLE"
        ? code
        : "EMBEDDED_REJECTED";
    const refusal =
      rejection === "EMBEDDED_INADMISSIBLE"
        ? ADMISSION_CODES.find((known) => known === named)
        : undefined;
    super(
      rejection,
      `mutation ${mutationId} was settled without being applied: ${recorded ?? rejection}`,
      {
        ...(refusal === undefined ? {} : { refusal }),
        ...(data === undefined ? {} : { data }),
      },
    );
    this.name = "ConvexEmbeddedMutationRejectedError";
  }
}

/** @internal */
export class EmbeddedHostedWriteIndeterminateError extends EmbeddedError {
  constructor(message: string) {
    super("EMBEDDED_HOSTED_INDETERMINATE", message);
    this.name = "ConvexEmbeddedHostedWriteIndeterminateError";
  }
}

/** @internal */
export function remoteDeploymentMismatch(error: unknown): boolean {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_PROTOCOL_MISMATCH";
}

/**
 * The error names a replication command sent after its remote shut down: the failure that shut it
 * down is the one to report.
 *
 * @internal
 */
export function remoteClosed(error: unknown): boolean {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_CLOSED";
}

/**
 * The error names a store instance its owner must reopen: a commit whose durable sync failed, or
 * any later call on the instance that failure ended.
 *
 * @internal
 */
export function storeReopen(error: unknown): boolean {
  return (
    error instanceof EmbeddedError &&
    (error.code === "EMBEDDED_COMMIT_INDETERMINATE" || error.code === "EMBEDDED_STORE_ENDED")
  );
}

/**
 * The error names a collaborative field this device holds only as a manifest: its state has not
 * reached the device, so nothing read or wrote it.
 *
 * @internal
 */
export function fieldPending(error: unknown): boolean {
  return error instanceof EmbeddedError && error.code === "EMBEDDED_FIELD_PENDING";
}
