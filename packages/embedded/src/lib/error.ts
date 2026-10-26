import { ConvexError, type Value } from "convex/values";

import {
  ADMISSION_CODES,
  CAPABILITY_CODES,
  type AdmissionCode,
  type CapabilityCode,
} from "./refusal";
import type { Cause, Failure } from "../storage/call";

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
    "the local store's outbox of unsent writes cannot be read; it was preserved and opens only after a reset",
  EMBEDDED_RUNTIME: "the device-local runtime could not start, or has since failed",
  EMBEDDED_REPLICATION: "replication failed while the device-local runtime stayed usable",
  EMBEDDED_DESYNC: "the deployment's disclosed members cannot be resolved by this replica",
  EMBEDDED_UNSUPPORTED:
    "the device cannot honour this part of Convex's surface: a refused option, a browser without OPFS, or a replicated function reaching a table not replicated",
  EMBEDDED_FIELD_PENDING:
    "a collaborative field's state has not reached this device; it is read or written once it has",
  EMBEDDED_INVALID_ARGUMENT: "a caller passed input the called API does not accept",
  EMBEDDED_INVARIANT: "an internal engine or binding assumption broke; this is a bug",
  EMBEDDED_SNAPSHOT_STALE:
    "a deployment mutation's search read a stale view older than its own transaction's snapshot, and was refused",
  EMBEDDED_DEFINITION: "a schema or function definition is invalid, or could not be bundled",
  EMBEDDED_REJECTED: "the application's own handler refused the write on the deployment",
  EMBEDDED_INADMISSIBLE: "the write crossed a bound, which its refusal names",
  EMBEDDED_REPLAY_RECLAIMED: "the deployment already settled and reclaimed the write",
  EMBEDDED_HOSTED_INDETERMINATE:
    "a hosted write returned no definitive result; the deployment may have committed it",
} as const;

/**
 * A stable machine-readable code carried by an {@link EmbeddedError}, and by the `data.code` of the
 * `ConvexError` the deployment throws for the same failure. Each code's meaning is listed at
 * `/reference/errors`.
 *
 * @remarks Persist or branch on the code, not on an error message.
 * @public
 */
export type EmbeddedErrorCode = keyof typeof EMBEDDED_ERROR_CODES;

/** The error code `name` is, or `undefined`. */
const embeddedErrorCode = (name: unknown): EmbeddedErrorCode | undefined =>
  Object.keys(EMBEDDED_ERROR_CODES).find((code): code is EmbeddedErrorCode => code === name);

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
 * An error raised by Convex Embedded with a machine-readable {@link EmbeddedErrorCode}. An
 * application's own error is rethrown as its handler threw it, never wrapped in one.
 *
 * @extends Error
 * @remarks Inspect {@link code} for recovery decisions; `message` is diagnostic text. Its `name`
 * is `"ConvexEmbeddedError"` unless a subclass overrides it.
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

/**
 * The error a failure the core reported is: its lexicon code's class, an application's
 * `ConvexError` for data without a code (as the deployment's query refused it when it names that
 * query's `path`), or the application's own error by its `name`. A coded failure that names the
 * error a handler threw keeps that `name`, which is Convex's where Convex throws plain `Error`.
 *
 * @internal
 */
export function embeddedFailure(
  failure: Failure,
  cause?: unknown,
  source: HostedSource = "Q",
): Error {
  const { message, name, data, path } = failure;
  const code = embeddedErrorCode(failure.code);
  if (code === undefined) {
    if (path !== undefined) return deployedError(source, path, message, data);
    if (data !== undefined) return new ConvexError(data);
    if (name === undefined) return new EmbeddedError("EMBEDDED_STORAGE", message, { cause });
    // An application's own error is the application's to type; it answers a retry as it was thrown.
    // oxlint-disable-next-line shape/no-untyped-error
    const error = new Error(message);
    error.name = name;
    return error;
  }
  const error = coded(failure, code, cause);
  if (name !== undefined) error.name = name;
  return error;
}

function coded(failure: Failure, code: EmbeddedErrorCode, cause: unknown): EmbeddedError {
  const { message, data } = failure;
  const refusal = [...ADMISSION_CODES, ...CAPABILITY_CODES].find(
    (known) => known === failure.refusal,
  );
  const options = { cause, ...(data === undefined ? {} : { data }) };
  if (code === "EMBEDDED_COMMIT_INDETERMINATE")
    return new IndeterminateMutationError(message, options);
  if (code === "EMBEDDED_STORE_ENDED") return new StoreEndedError(message, options);
  if (code === "EMBEDDED_CLOSED") return new EmbeddedClosedError(message);
  if (code === "EMBEDDED_INVALID_ARGUMENT" && refusal === undefined)
    return new EmbeddedInvalidArgumentError(message);
  const admission = ADMISSION_CODES.find((known) => known === refusal);
  if (code === "EMBEDDED_INADMISSIBLE" && admission !== undefined)
    return new EmbeddedInadmissibleError(admission, { cause, message });
  return new EmbeddedError(code, message, {
    ...options,
    ...(refusal === undefined ? {} : { refusal }),
  });
}

/**
 * The error a call that never reached the core's reply failed with: a native module's error, whose
 * message is the failure's record as JSON, or any other error as it is.
 *
 * @internal
 */
export function storageError(error: unknown): Error {
  if (error instanceof Error) {
    const failure = bridgeFailure(error.message);
    return failure === undefined ? error : embeddedFailure(failure, error);
  }
  return new EmbeddedError("EMBEDDED_STORAGE", String(error));
}

function bridgeFailure(text: string): Failure | undefined {
  try {
    const parsed: unknown = JSON.parse(text);
    if (typeof parsed !== "object" || parsed === null) return undefined;
    const field = (name: string) => {
      const held: unknown = Reflect.get(parsed, name);
      return typeof held === "string" ? held : undefined;
    };
    const message = field("message");
    if (message === undefined) return undefined;
    const code = field("code");
    const refusal = field("refusal");
    return {
      message,
      ...(code === undefined ? {} : { code }),
      ...(refusal === undefined ? {} : { refusal }),
    };
  } catch {
    return undefined;
  }
}

/** A cause the core reported on a tick as the error it names. @internal */
export function causeError(cause: Cause): EmbeddedError {
  return new EmbeddedError(embeddedErrorCode(cause.code) ?? "EMBEDDED_REPLICATION", cause.message);
}

/**
 * The error a query's watch or an action throws when the deployment failed it: the one convex-js's
 * client throws (`createHybridErrorStacktrace`, `forwardData`), its redacted `message` behind the
 * function's path, a `ConvexError` carrying the `data` the handler threw, else a plain `Error`.
 *
 * @internal
 */
export function deployedError(
  source: HostedSource,
  path: string,
  message: string,
  data: Value | undefined,
): Error {
  const text = `[CONVEX ${source}(${path})] ${message}\n  Called by client`;
  if (data === undefined) {
    // Convex's client throws a deployment's untyped failure as a plain `Error`.
    // oxlint-disable-next-line shape/no-untyped-error
    return new Error(text);
  }
  const error = new ConvexError<Value>(text);
  error.data = data;
  return error;
}

/**
 * What failed on the deployment, as Convex's client prefixes its errors: a query, a mutation or
 * an action.
 */
export type HostedSource = "Q" | "M" | "A";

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
 * A call on a store instance that a failed durable sync ended. The core reopens the same storage
 * (docs/laws/settlement.md); the call itself did nothing and may be issued again.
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
 * This browsing context offers no Origin Private File System the store can use, so the client does
 * not open: `check` names what it lacks.
 *
 * @internal
 */
export class StorageUnavailableError extends EmbeddedError {
  constructor(
    readonly check: "opfs-missing" | "opfs-refused" | "sync-access-missing",
    message: string,
    options?: ErrorOptions,
  ) {
    super("EMBEDDED_UNSUPPORTED", message, options);
    this.name = "ConvexEmbeddedStorageUnavailableError";
  }
}

const STORE_HELD = "ConvexEmbeddedStoreHeldError";

/**
 * A store file the browser refused because a context that has ended still holds it: WebKit grants
 * an ended worker's locks before it has closed every access handle that worker held, and no event
 * says when it has. It crosses a worker by its name.
 *
 * @internal
 */
export class StoreHeldError extends EmbeddedError {
  constructor(options?: ErrorOptions) {
    super(
      "EMBEDDED_STORAGE",
      "ConvexEmbeddedClient browser storage is still held by a worker that has ended; the store opens again on the application's next call or the page's next network, visibility or focus event.",
      options,
    );
    this.name = STORE_HELD;
  }

  static decode(this: void, error: unknown): EmbeddedError | undefined {
    return error instanceof EmbeddedError &&
      error.code === "EMBEDDED_STORAGE" &&
      error.name === STORE_HELD
      ? error
      : undefined;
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
  /** @param convex Convex refuses this input with a plain `Error`, whose name this error then has. */
  constructor(message: string, convex = false) {
    super("EMBEDDED_INVALID_ARGUMENT", message);
    this.name = convex ? "Error" : "ConvexEmbeddedInvalidArgumentError";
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

/**
 * The error names a store instance that ended: a commit whose durable sync failed, or any call on
 * the instance after it. A reset lets go of such an instance before it deletes the store.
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
