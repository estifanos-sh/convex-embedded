/**
 * The `CGRP/v1` group prelude: the first 75 bytes of an authored group.
 *
 * Reading it is how a group is classified before its body is allocated, which is why
 * `declaredBytes` keeps its whole structural `u32` domain here. The 262,144-byte ceiling is
 * admission's, not this decoder's — a group declaring more is structurally valid and refused later,
 * outer-only, before identity publication (`law:crdt-native-schema-v1`).
 */

const MAGIC = Uint8Array.of(0x43, 0x47, 0x52, 0x50); // "CGRP"
const VERSION = 1;

/** magic 4 || version 1 || declaredBytes 4 || groupId 24 || epoch 8 || contextRoot 32 || count 2 */
export const GROUP_PRELUDE_BYTES = 75;
const MAGIC_END = 4;
const VERSION_END = MAGIC_END + 1;
const DECLARED_END = VERSION_END + 4;
const GROUP_ID_END = DECLARED_END + 24;
const EPOCH_END = GROUP_ID_END + 8;
const CONTEXT_ROOT_END = EPOCH_END + 32;

/** An `ActorId` is the group id's leading 16 bytes and cannot be all zero (`law:crdt-identity-v1`). */
const ACTOR_BYTES = 16;
/** An operation ordinal is a `u8`, so a group carries 1..256 of them. */
const MAX_OPERATIONS = 256;

export type GroupPreludeRejection =
  | "truncated"
  | "invalidMagic"
  | "unsupportedVersion"
  | "declaredLengthMismatch"
  | "zeroActor"
  | "emptyGroup"
  | "limitExceeded";

export type GroupPrelude = {
  readonly declaredBytes: number;
  readonly groupIdHex: string;
  readonly epoch: string;
  readonly authorContextRootHex: string;
  readonly operationCount: number;
};

export type GroupPreludeResult =
  | ({ readonly status: "valid" } & GroupPrelude)
  | { readonly status: "rejected"; readonly code: GroupPreludeRejection };

const hex = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

const readU32 = (bytes: Uint8Array, at: number): number =>
  ((bytes[at]! << 24) >>> 0) + (bytes[at + 1]! << 16) + (bytes[at + 2]! << 8) + bytes[at + 3]!;

const readU64 = (bytes: Uint8Array, at: number): bigint => {
  let value = 0n;
  for (let index = at; index < at + 8; index += 1) value = (value << 8n) | BigInt(bytes[index]!);
  return value;
};

const rejected = (code: GroupPreludeRejection): GroupPreludeResult => ({
  status: "rejected",
  code,
});

/**
 * Decodes the prelude of one authored group.
 *
 * The order of the checks is itself the contract, not an implementation detail: the corpus pins a
 * wrong magic ahead of an unsupported version, a zero actor ahead of both a truncated epoch and a
 * declared-length mismatch, and that mismatch ahead of an out-of-range operation count. Reordering
 * them reports a different fault for the same bytes.
 *
 * `enclosingFrameBytes` is what the carrier says this group occupies. It is compared rather than
 * trusted, so a group cannot declare one length and be framed at another.
 */
export function decodeGroupPrelude(
  bytes: Uint8Array,
  enclosingFrameBytes: number,
): GroupPreludeResult {
  if (bytes.length < MAGIC_END) return rejected("truncated");
  if (MAGIC.some((byte, index) => bytes[index] !== byte)) return rejected("invalidMagic");
  if (bytes.length < VERSION_END) return rejected("truncated");
  if (bytes[MAGIC_END] !== VERSION) return rejected("unsupportedVersion");
  if (bytes.length < DECLARED_END) return rejected("truncated");
  if (bytes.length < GROUP_ID_END) return rejected("truncated");

  // The actor is judged as soon as its bytes are complete, ahead of the rest of the prelude: the
  // corpus puts a zero actor before both a truncated epoch and a declared-length mismatch.
  const groupId = bytes.subarray(DECLARED_END, GROUP_ID_END);
  if (groupId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) return rejected("zeroActor");

  if (bytes.length < EPOCH_END) return rejected("truncated");
  if (bytes.length < CONTEXT_ROOT_END) return rejected("truncated");
  if (bytes.length < GROUP_PRELUDE_BYTES) return rejected("truncated");

  // Length is judged only once the whole prelude is present, so incomplete bytes are reported as
  // the truncation they are rather than as a length the sender never finished stating.
  const declaredBytes = readU32(bytes, VERSION_END);
  if (declaredBytes < GROUP_PRELUDE_BYTES || declaredBytes !== enclosingFrameBytes) {
    return rejected("declaredLengthMismatch");
  }

  const operationCount = (bytes[CONTEXT_ROOT_END]! << 8) + bytes[CONTEXT_ROOT_END + 1]!;
  if (operationCount === 0) return rejected("emptyGroup");
  if (operationCount > MAX_OPERATIONS) return rejected("limitExceeded");

  return {
    status: "valid",
    declaredBytes,
    groupIdHex: hex(groupId),
    epoch: readU64(bytes, GROUP_ID_END).toString(10),
    authorContextRootHex: hex(bytes.subarray(EPOCH_END, CONTEXT_ROOT_END)),
    operationCount,
  };
}
