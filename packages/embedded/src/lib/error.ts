import { ConvexError, type Value } from "convex/values";

import {
  ADMISSION_CODES,
  CAPABILITY_CODES,
  STORAGE_CODES,
  type AdmissionCode,
  type CapabilityCode,
  type StorageCode,
} from "./refusal";
import { EMBEDDED_ERROR_CODES } from "../contract/codes";
import type { Failure } from "../storage/call";
import type { Reopen } from "../../../../docs/spec/storage/end.md";
import type { Data, Redacted } from "../../../../docs/spec/errors/redaction.yaml";
import type {
  Convex,
  Deployed,
  Embedded,
  Failure as Recorded,
  Hosted,
  Listener,
} from "../../../../docs/spec/errors/names.yaml";
import type {
  Argument,
  Bridged,
  Definition,
  Inadmissible,
  Invariant,
  PeerRefused,
  Rejected,
  Runtime,
  Sealed,
  Settled,
  Stable,
  Stale,
  Storage,
  Store,
  Typed,
} from "../../../../docs/spec/errors/codes.yaml";
import type { Appended } from "../../../../docs/spec/sync/keys.yaml";
import type { Held, Unsupported } from "../../../../docs/spec/storage/opfs.md";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Recorded} */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** {@link Typed} */
export function asError(error: unknown): Error {
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_RUNTIME", String(error));
}

/** {@link Listener} */
export function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}

/** {@link Listener} */
export function reportListenerError(error: unknown): void {
  if ("reportError" in globalThis && typeof globalThis.reportError === "function") {
    globalThis.reportError(error);
    return;
  }
  queueMicrotask(() => {
    throw error;
  });
}

export { EMBEDDED_ERROR_CODES };

/** {@link Typed} {@link Stable} */
export type EmbeddedErrorCode = keyof typeof EMBEDDED_ERROR_CODES;

/** {@link Typed} */
const embeddedErrorCode = (name: unknown): EmbeddedErrorCode | undefined =>
  Object.keys(EMBEDDED_ERROR_CODES).find((code): code is EmbeddedErrorCode => code === name);

/** {@link Runtime} */
export const EMBEDDED_RESIDUAL_ERROR_CODES = [
  "EMBEDDED_RUNTIME",
  "EMBEDDED_REPLICATION",
] as const satisfies readonly EmbeddedErrorCode[];

/** {@link Store} {@link Storage} */
export const EMBEDDED_NARROWER_CONNECTION_ERROR_CODES = [
  "EMBEDDED_COMMIT_INDETERMINATE",
  "EMBEDDED_STORE_ENDED",
  "EMBEDDED_STORE_INCOMPATIBLE",
  "EMBEDDED_DESYNC",
  "EMBEDDED_PROTOCOL_MISMATCH",
  "EMBEDDED_STORAGE",
  "EMBEDDED_INVARIANT",
] as const satisfies readonly EmbeddedErrorCode[];

export const EMBEDDED_CONNECTION_ERROR_CODES = [
  ...EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  ...EMBEDDED_RESIDUAL_ERROR_CODES,
] as const;

/** {@link Typed} {@link Embedded} */
export class EmbeddedError extends Error {
  readonly code: EmbeddedErrorCode;
  /** {@link Inadmissible} {@link Capability} {@link Storage} */
  readonly refusal?: AdmissionCode | CapabilityCode | StorageCode;
  /** {@link Rejected} */
  readonly data?: Value;

  /** {@link Typed} */
  constructor(
    code: EmbeddedErrorCode,
    message: string = EMBEDDED_ERROR_CODES[code],
    options?: ErrorOptions & {
      refusal?: AdmissionCode | CapabilityCode | StorageCode;
      data?: Value;
    },
  ) {
    super(message, options);
    this.name = "ConvexEmbeddedError";
    this.code = code;
    if (options?.refusal !== undefined) this.refusal = options.refusal;
    if (options !== undefined && "data" in options) this.data = options.data;
  }
}

/** {@link Recorded} {@link Convex} */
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
    return new ApplicationError(message, name);
  }
  const error = coded(failure, code, cause);
  if (name !== undefined) error.name = name;
  return error;
}

function coded(failure: Failure, code: EmbeddedErrorCode, cause: unknown): EmbeddedError {
  const { message, data } = failure;
  const refusal = [...ADMISSION_CODES, ...CAPABILITY_CODES, ...STORAGE_CODES].find(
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

/** {@link Recorded} {@link Bridged} */
export function storageError(error: unknown): Error {
  if (error instanceof EmbeddedError || error instanceof ConvexError) return error;
  if (!(error instanceof Error)) return new EmbeddedError("EMBEDDED_STORAGE", String(error));
  const failure = bridgeFailure(error.message);
  if (failure !== undefined) return embeddedFailure(failure, error);
  return Reflect.has(error, "syscall")
    ? new EmbeddedStorageError(error.message, { cause: error })
    : new EmbeddedInvariantError(error.message, { cause: error });
}

/** {@link Storage} */
export class EmbeddedStorageError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    const refusal = decodeStorageCode(options?.cause);
    super("EMBEDDED_STORAGE", message, refusal === undefined ? options : { ...options, refusal });
  }
}

/** {@link Storage} */
export function decodeStorageCode(error: unknown): StorageCode | undefined {
  if (typeof error !== "object" || error === null) return undefined;
  const name: unknown = Reflect.get(error, "name");
  const code: unknown = Reflect.get(error, "code");
  return name === "QuotaExceededError" || code === "ENOSPC" || code === "EDQUOT"
    ? "full"
    : undefined;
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

/** {@link Deployed} */
export function deployedError(
  source: HostedSource,
  path: string,
  message: string,
  data: Value | undefined,
): Error {
  const text = `[CONVEX ${source}(${path})] ${message}\n  Called by client`;
  if (data === undefined) return new ApplicationError(text);
  const error = new ConvexError<Value>(text);
  error.data = data;
  return error;
}

/** {@link Deployed} */
export type HostedSource = "Q" | "M" | "A";

/** {@link Settled} */
export class IndeterminateMutationError extends EmbeddedError {
  constructor(
    message = "Mutation was accepted but its final result is indeterminate.",
    options?: ErrorOptions,
  ) {
    super("EMBEDDED_COMMIT_INDETERMINATE", message, options);
    this.name = "ConvexEmbeddedMutationIndeterminateError";
  }
}

/** {@link Reopen} */
export class StoreEndedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_STORE_ENDED, options?: ErrorOptions) {
    super("EMBEDDED_STORE_ENDED", message, options);
    this.name = "ConvexEmbeddedStoreEndedError";
  }
}

/** {@link Unsupported} */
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

/** {@link Held} */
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

/** {@link Embedded} */
export class EmbeddedClosedError extends EmbeddedError {
  constructor(message = "ConvexEmbeddedClient has already been closed.") {
    super("EMBEDDED_CLOSED", message);
    this.name = "ConvexEmbeddedClosedError";
  }
}

/** {@link Embedded} */
export class EmbeddedOfflineError extends EmbeddedError {
  constructor(message = "This Convex function requires a configured hosted deployment.") {
    super("EMBEDDED_OFFLINE", message);
    this.name = "ConvexEmbeddedOfflineError";
  }
}

/** {@link Embedded} */
export class EmbeddedUnsupportedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_UNSUPPORTED) {
    super("EMBEDDED_UNSUPPORTED", message);
    this.name = "ConvexEmbeddedUnsupportedError";
  }
}

/** {@link Argument} {@link Convex} */
export class EmbeddedInvalidArgumentError extends EmbeddedError {
  /** {@link Convex} */
  constructor(message: string, convex = false) {
    super("EMBEDDED_INVALID_ARGUMENT", message);
    this.name = convex ? "Error" : "ConvexEmbeddedInvalidArgumentError";
  }
}

/** {@link Inadmissible} */
export class EmbeddedInadmissibleError extends EmbeddedError {
  declare readonly refusal: AdmissionCode;

  /** {@link Inadmissible} {@link Convex} */
  constructor(
    refusal: AdmissionCode,
    options?: ErrorOptions & { message?: string; convex?: boolean },
  ) {
    const {
      message = `the write was refused: ${refusal}`,
      convex = false,
      ...rest
    } = options ?? {};
    super("EMBEDDED_INADMISSIBLE", message, { ...rest, refusal });
    this.name = convex ? "Error" : "ConvexEmbeddedInadmissibleError";
  }
}

/** {@link Invariant} */
export class EmbeddedInvariantError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    super("EMBEDDED_INVARIANT", message, options);
    this.name = "ConvexEmbeddedInvariantError";
  }
}

/** {@link Definition} */
export class EmbeddedDefinitionError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    super("EMBEDDED_DEFINITION", message, options);
    this.name = "ConvexEmbeddedDefinitionError";
  }
}

/** {@link Stale} */
export const EMBEDDED_SNAPSHOT_STALE = "EMBEDDED_SNAPSHOT_STALE";

/** {@link Hosted} */
export function hostedError(
  code: EmbeddedErrorCode | typeof EMBEDDED_SNAPSHOT_STALE,
  message: string,
): ConvexError<{ code: EmbeddedErrorCode | typeof EMBEDDED_SNAPSHOT_STALE; message: string }> {
  return new ConvexError({ code, message });
}

/** {@link Hosted} */
export function capabilityRefused(
  refusal: CapabilityCode,
  message: string,
): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; refusal: CapabilityCode }> {
  return new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message, refusal });
}

/** {@link Hosted} {@link PeerRefused} */
export function peerRefused(
  message: string,
): ConvexError<{ code: "EMBEDDED_PEER_REFUSED"; reason: "identity"; message: string }> {
  return new ConvexError({ code: "EMBEDDED_PEER_REFUSED", reason: "identity", message });
}

/** {@link Hosted} {@link Sealed} */
export function unsuited(
  message: string,
): ConvexError<{ code: "EMBEDDED_SEALED"; reason: "unsuited"; message: string }> {
  return new ConvexError({ code: "EMBEDDED_SEALED", reason: "unsuited", message });
}

/** {@link Hosted} {@link Appended} */
export function removedRefused<Removed extends Value>(
  message: string,
  removed: Removed,
): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; removed: Removed }> {
  return new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message, removed });
}

/** {@link Hosted} */
export function replicaRefused(): ConvexError<{
  code: EmbeddedErrorCode | typeof EMBEDDED_SNAPSHOT_STALE;
  message: string;
}> {
  return hostedError(
    "EMBEDDED_INVALID_ARGUMENT",
    "Replica ID must be a nonzero lowercase 32-hex value.",
  );
}

/** {@link Hosted} {@link Inadmissible} */
export function inadmissible(
  refusal: AdmissionCode,
): ConvexError<{ code: "EMBEDDED_INADMISSIBLE"; refusal: AdmissionCode }>;
export function inadmissible(
  refusal: AdmissionCode,
  message: string,
): ConvexError<{ code: "EMBEDDED_INADMISSIBLE"; refusal: AdmissionCode; message: string }>;
export function inadmissible(refusal: AdmissionCode, message?: string) {
  return new ConvexError(
    message === undefined
      ? { code: "EMBEDDED_INADMISSIBLE", refusal }
      : { code: "EMBEDDED_INADMISSIBLE", refusal, message },
  );
}

/** {@link Hosted} */
export function hostedFailure(error: EmbeddedError): ConvexError<Record<string, string>> {
  const admission = ADMISSION_CODES.find((known) => known === error.refusal);
  if (error.code === "EMBEDDED_INADMISSIBLE" && admission !== undefined)
    return inadmissible(admission, error.message);
  const capability = CAPABILITY_CODES.find((known) => known === error.refusal);
  if (error.code === "EMBEDDED_INVALID_ARGUMENT" && capability !== undefined)
    return capabilityRefused(capability, error.message);
  return hostedError(error.code, error.message);
}

/** {@link Recorded} {@link Bridged} */
export class ApplicationError extends Error {
  constructor(message: string, name = "Error") {
    super(message);
    this.name = name;
  }
}

/** {@link Deployed} */
export class RedactedError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "Error";
  }
}

/** {@link Redacted} {@link Data} */
export function redacted(
  error: unknown,
  requestId?: string,
): { readonly message: string; readonly data?: Value } {
  if (error instanceof RedactedError) return { message: error.message };
  // docs/spec/errors/redaction.yaml, Always
  console.error(error);
  const message =
    requestId === undefined ? "Server Error" : `[Request ID: ${requestId}] Server Error`;
  if (error instanceof ConvexError) return { message, data: error.data };
  if (error instanceof EmbeddedError) return { message, data: hostedFailure(error).data };
  return { message };
}

/** {@link Reopen} */
export function storeReopen(error: unknown): boolean {
  return (
    error instanceof EmbeddedError &&
    (error.code === "EMBEDDED_COMMIT_INDETERMINATE" || error.code === "EMBEDDED_STORE_ENDED")
  );
}
