import { ConvexError, convexToJson, jsonToConvex, type Value } from "convex/values";

import {
  ADMISSION_CODES,
  CAPABILITY_CODES,
  STORAGE_CODES,
  type AdmissionCode,
  type CapabilityCode,
  type StorageCode,
} from "./refusal";
import { EMBEDDED_ERROR_CODES } from "../contract/codes";
import { reach } from "../contract/reach";
import type { Deployment } from "../../../../docs/spec/mutations/replay.yaml";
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
  Forged,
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
import type { Appended, Declined } from "../../../../docs/spec/sync/keys.yaml";
import type { Held, Unsupported } from "../../../../docs/spec/storage/opfs.md";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Recorded} */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** {@link Forged} */
const CONVEX = Symbol.for("ConvexError");

/** {@link Forged} */
export function serialized(thrown: unknown): unknown {
  if (typeof thrown !== "object" || thrown === null || !(CONVEX in thrown)) return thrown;
  const held: unknown = Reflect.get(thrown, "data");
  const json: unknown = Reflect.apply(convexToJson, undefined, [
    held === undefined ? null : Reflect.get(thrown, "data"),
  ]);
  Object.assign(thrown, { data: JSON.stringify(json) });
  Object.assign(thrown, { ConvexErrorSymbol: CONVEX });
  return thrown;
}

/** {@link Forged} */
export function extracted(
  thrown: unknown,
): { name: string; message: string; stack: string; frames?: unknown; data?: Value } | undefined {
  if (!erroneous(thrown)) return undefined;
  const got = (key: PropertyKey): { value: unknown } | undefined => {
    try {
      return { value: Reflect.get(thrown, key) };
    } catch {
      return undefined;
    }
  };
  const text = (read: { value: unknown } | undefined, absent: string): string => {
    if (read === undefined || read.value === undefined) return absent;
    try {
      // oxlint-disable-next-line typescript/no-base-to-string -- docs/spec/errors/codes.yaml, Forged
      return typeof read.value === "symbol" ? absent : String(read.value);
    } catch {
      return absent;
    }
  };
  const name = text(got("name"), "Error");
  const message = text(got("message"), "");
  const stack = got("stack")?.value;
  if (typeof stack !== "string") return undefined;
  const frames = got("__frameData")?.value;
  if (frames !== undefined && typeof frames !== "string") return undefined;
  const read = { name, message, stack, ...(frames === undefined ? {} : { frames }) };
  const key = propertyKey(got("ConvexErrorSymbol"));
  if (key === undefined || got(key)?.value !== true) return read;
  const data = got("data")?.value;
  if (typeof data !== "string") return undefined;
  try {
    return { ...read, data: jsonToConvex(JSON.parse(data)) };
  } catch {
    return undefined;
  }
}

/** {@link Forged} */
function propertyKey(read: { value: unknown } | undefined): PropertyKey | undefined {
  if (read === undefined) return undefined;
  const value = read.value;
  if (typeof value === "symbol" || typeof value === "string" || typeof value === "number")
    return value;
  try {
    return String(value);
  } catch {
    return undefined;
  }
}

/** {@link Forged} */
function erroneous(value: unknown): value is object {
  if (!native(value)) return false;
  for (let at = Reflect.getPrototypeOf(value); at !== null; at = Reflect.getPrototypeOf(at))
    if (at === Error.prototype) return true;
  return false;
}

/** {@link Forged} */
export function thrownText(value: unknown): string {
  for (const read of RECEIVERS)
    try {
      Reflect.apply(read, value, []);
    } catch (error) {
      const message = error instanceof TypeError ? error.message : "";
      const at = message.indexOf(RECEIVER);
      return at < 0 ? message : message.slice(at + RECEIVER.length);
    }
  return "";
}

/** {@link Forged} */
const RECEIVER = "incompatible receiver ";

/** {@link Forged} */
const RECEIVERS = [
  Reflect.getOwnPropertyDescriptor(ArrayBuffer.prototype, "byteLength")?.get,
  Reflect.getOwnPropertyDescriptor(Map.prototype, "size")?.get,
].filter((read) => read !== undefined);

/** {@link Forged} */
const IS_ERROR: unknown = Reflect.get(Error, "isError");

/** {@link Forged} */
function native(value: unknown): value is Error {
  return typeof IS_ERROR === "function" && Reflect.apply(IS_ERROR, Error, [value]) === true;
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

/** {@link Typed} */
export type EmbeddedData = {
  readonly code: EmbeddedErrorCode;
  /** {@link Inadmissible} {@link Capability} {@link Storage} */
  readonly refusal?: AdmissionCode | CapabilityCode | StorageCode;
  /** {@link Rejected} */
  readonly data?: Value;
};

/** {@link Forged} */
const BUILT = Symbol("ConvexEmbeddedBuilt");

/** {@link Forged} {@link Hosted} */
function built<E extends Error>(error: E): E {
  Object.defineProperty(error, BUILT, { value: true });
  const words: unknown =
    error instanceof ConvexError ? Reflect.get(Object(error.data), "message") : undefined;
  if (typeof words === "string") error.message = words;
  return error;
}

/** {@link Typed} {@link Embedded} */
export class EmbeddedError extends ConvexError<EmbeddedData> {
  /** {@link Typed} */
  constructor(
    code: EmbeddedErrorCode,
    message: string = EMBEDDED_ERROR_CODES[code],
    options?: ErrorOptions & {
      refusal?: AdmissionCode | CapabilityCode | StorageCode;
      data?: Value;
    },
  ) {
    super({
      code,
      ...(options?.refusal === undefined ? {} : { refusal: options.refusal }),
      ...(options?.data === undefined ? {} : { data: options.data }),
    });
    this.message = message;
    this.name = "ConvexEmbeddedError";
    if (options?.cause !== undefined) this.cause = options.cause;
  }
}

/** {@link Forged} */
export function vouched<E>(error: E): E {
  if (error instanceof ConvexError && !Reflect.has(error, BUILT)) built(error);
  return error;
}

/** {@link Forged} */
export function builtData(error: unknown): unknown {
  if (!native(error) || !Reflect.has(error, BUILT)) return undefined;
  const coded = uncaught(error);
  return coded instanceof ConvexError ? coded.data : undefined;
}

/** {@link Hosted}, {@link Forged} */
export function answerable<E>(error: E): E | ReturnType<typeof hostedFailure> {
  return native(error) && error instanceof EmbeddedError ? hostedFailure(error) : error;
}

/** {@link Convex} */
export function caught(error: unknown): unknown {
  if (builtData(error) === undefined || !(error instanceof ConvexError)) return error;
  const coded = answerable(error);
  const { refusal, message }: { refusal?: unknown; message?: unknown } = Object(coded.data);
  if (typeof message !== "string" || (error.name !== "Error" && refusal !== "limitExceeded"))
    return error;
  const plain = new ApplicationError(message);
  Object.defineProperty(plain, BUILT, { value: coded });
  return plain;
}

/** {@link Convex} {@link Hosted} */
export function uncaught(error: unknown): unknown {
  if (!native(error)) return error;
  const coded: unknown = Reflect.get(error, BUILT);
  if (!(coded instanceof ConvexError)) return error;
  const { message }: { message?: unknown } = Object(coded.data);
  return error.message === message ? coded : error;
}

/** {@link Argument} {@link Convex} */
export function mistaken(message: string): ReturnType<typeof hostedError> {
  return named(hostedError("EMBEDDED_INVALID_ARGUMENT", message), "Error");
}

/** {@link Convex} */
function named<E extends Error>(error: E, name: string | undefined): E {
  if (name === "Error") error.name = name;
  return error;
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
    built(this);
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
    built(this);
  }
}

/** {@link Reopen} */
export class StoreEndedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_STORE_ENDED, options?: ErrorOptions) {
    super("EMBEDDED_STORE_ENDED", message, options);
    this.name = "ConvexEmbeddedStoreEndedError";
    built(this);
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
    built(this);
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
    built(this);
  }

  static decode(this: void, error: unknown): EmbeddedError | undefined {
    return error instanceof EmbeddedError &&
      error.data.code === "EMBEDDED_STORAGE" &&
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
    built(this);
  }
}

/** {@link Embedded} */
export class EmbeddedOfflineError extends EmbeddedError {
  constructor(message = "This Convex function requires a configured hosted deployment.") {
    super("EMBEDDED_OFFLINE", message);
    this.name = "ConvexEmbeddedOfflineError";
    built(this);
  }
}

/** {@link Embedded} */
export class EmbeddedUnsupportedError extends EmbeddedError {
  constructor(message: string = EMBEDDED_ERROR_CODES.EMBEDDED_UNSUPPORTED) {
    super("EMBEDDED_UNSUPPORTED", message);
    this.name = "ConvexEmbeddedUnsupportedError";
    built(this);
  }
}

/** {@link Argument} {@link Convex} */
export class EmbeddedInvalidArgumentError extends EmbeddedError {
  /** {@link Convex} */
  constructor(message: string, convex = false) {
    super("EMBEDDED_INVALID_ARGUMENT", message);
    this.name = convex ? "Error" : "ConvexEmbeddedInvalidArgumentError";
    built(this);
  }
}

/** {@link Inadmissible} */
export class EmbeddedInadmissibleError extends EmbeddedError {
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
    built(this);
  }
}

/** {@link Invariant} */
export class EmbeddedInvariantError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    super("EMBEDDED_INVARIANT", message, options);
    this.name = "ConvexEmbeddedInvariantError";
    built(this);
  }
}

/** docs/spec/runtime/limits/transactions.yaml, Reserved */
export class ReserveSpentError extends Error {
  constructor() {
    super("the transaction holds no room for one more document");
    this.name = "ReserveSpentError";
  }
}

/** docs/spec/runtime/limits/transactions.yaml, Reserved */
export function spent(): ReserveSpentError {
  return new ReserveSpentError();
}

/** {@link Definition} */
export class EmbeddedDefinitionError extends EmbeddedError {
  constructor(message: string, options?: ErrorOptions) {
    super("EMBEDDED_DEFINITION", message, options);
    this.name = "ConvexEmbeddedDefinitionError";
    built(this);
  }
}

/** {@link Stale} */
export const EMBEDDED_SNAPSHOT_STALE = "EMBEDDED_SNAPSHOT_STALE";

/** {@link Forged} */
export function unmade(error: unknown): unknown {
  if (builtData(error) !== undefined) return error;
  console.error(error);
  return new Error("The push failed with an error that is not the library's, which its log holds.");
}

/** {@link Forged} */
export function unwound<Data extends Record<string, Value>>(
  data: Data,
  named?: string,
): ConvexError<Data> {
  const { stackTraceLimit } = Error;
  Error.stackTraceLimit = 0;
  try {
    const thrown = vouched(new ConvexError(data));
    if (named !== undefined) thrown.message = named;
    return thrown;
  } finally {
    Error.stackTraceLimit = stackTraceLimit;
  }
}

/** {@link Hosted} */
export function hostedError(
  code: EmbeddedErrorCode | typeof EMBEDDED_SNAPSHOT_STALE,
  message: string,
): ConvexError<{ code: EmbeddedErrorCode | typeof EMBEDDED_SNAPSHOT_STALE; message: string }> {
  return built(new ConvexError({ code, message }));
}

/** {@link Deployment} */
export function unreached(what: string): ReturnType<typeof hostedError> {
  return hostedError("EMBEDDED_UNSUPPORTED", reach("replicated", what));
}

/** {@link Rejected} */
export function movedRefused(
  message: string,
): ConvexError<{ code: "EMBEDDED_REJECTED"; reason: "moved"; message: string }> {
  return built(new ConvexError({ code: "EMBEDDED_REJECTED", message, reason: "moved" }));
}

/** {@link Hosted} {@link PeerRefused} */
export function peerRefused(
  message: string,
): ConvexError<{ code: "EMBEDDED_PEER_REFUSED"; reason: "identity"; message: string }> {
  return built(new ConvexError({ code: "EMBEDDED_PEER_REFUSED", message, reason: "identity" }));
}

/** {@link Hosted} {@link Sealed} */
export function unsuited(
  message: string,
): ConvexError<{ code: "EMBEDDED_SEALED"; reason: "unsuited"; message: string }> {
  return built(new ConvexError({ code: "EMBEDDED_SEALED", message, reason: "unsuited" }));
}

/** {@link Hosted} {@link Appended} */
export function removedRefused<Removed extends Value>(
  message: string,
  removed: Removed,
): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; removed: Removed }> {
  return built(new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message, removed }));
}

/** {@link Hosted} {@link Declined} */
export function senderRefused(
  message: string,
): ConvexError<{ code: "EMBEDDED_INVALID_ARGUMENT"; message: string; sender: "refused" }> {
  return built(new ConvexError({ code: "EMBEDDED_INVALID_ARGUMENT", message, sender: "refused" }));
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

/** {@link Document} */
const LIMITED =
  /^(?:Invalid argument `value` for `db\.(?:insert|patch|replace)`: )?(?:Value is too large|Object has too many fields|Document is too nested|Value is too nested|Array length is too long) \(/;

/** {@link Document} */
export function limited(error: unknown): unknown {
  if (!(error instanceof Error)) return error;
  return LIMITED.test(error.message) ? inadmissible("limitExceeded", error.message) : error;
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
  return built(
    new ConvexError(
      message === undefined
        ? { code: "EMBEDDED_INADMISSIBLE", refusal }
        : { code: "EMBEDDED_INADMISSIBLE", message, refusal },
    ),
  );
}

/** docs/spec/mutations/online.yaml, Barrier */
export function sealedArgument(): EmbeddedError {
  return new EmbeddedError(
    "EMBEDDED_REJECTED",
    "This call was waiting to send unencrypted an argument the application encrypts, so it was not run.",
    { data: { reason: "sealed" } },
  );
}

/** docs/spec/mutations/online.yaml, Barrier */
export function unheldAudience(): EmbeddedError {
  return new EmbeddedError(
    "EMBEDDED_UNHELD",
    "This device holds no keyring of an audience this call's argument names, so it was not run.",
  );
}

/** {@link Hosted} {@link Embedded} */
export function hostedFailure({
  message,
  name,
  data: { code, data, refusal },
}: Pick<EmbeddedError, "data" | "message"> & { name?: string }): ConvexError<
  EmbeddedData & { message: string }
> {
  const failure = new ConvexError({
    code,
    ...(data === undefined ? {} : { data }),
    message,
    ...(refusal === undefined ? {} : { refusal }),
  });
  return named(built(failure), name);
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
  if (error instanceof EmbeddedError) return { message, data: hostedFailure(error).data };
  if (error instanceof ConvexError) return { message, data: error.data };
  return { message };
}

/** {@link Reopen} */
export function storeReopen(error: unknown): boolean {
  return (
    error instanceof EmbeddedError &&
    (error.data.code === "EMBEDDED_COMMIT_INDETERMINATE" ||
      error.data.code === "EMBEDDED_STORE_ENDED")
  );
}
