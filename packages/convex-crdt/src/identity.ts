const ACTOR_BYTES = 16;
const GROUP_BYTES = 24;
const OPERATION_BYTES = 25;
const SCALAR_BYTES = 27;
const IDENTITY_KEY_BYTES = 32;
const REPLAY_ID_BYTES_MAX = 128;
const MUTATION_ID_BYTES_MAX = 128;
const TABLE_BYTES_MAX = 128;
const FIELD_BYTES_MAX = 1024;
const TOKEN_IDENTIFIER_BYTES_MAX = 1024;
const MAX_U64 = 0xffff_ffff_ffff_ffffn;
const MAX_OPERATION_ORDINAL = 0xff;
const MAX_SCALAR_OFFSET = 0x7fff;
const ACTOR_MINT_ATTEMPTS = 16;
const FINGERPRINT_DOMAIN = new TextEncoder().encode("convex-crdt/group-fingerprint/v1\0");
const OUTER_OWNER_DOMAIN = new TextEncoder().encode("convex-crdt/outer-owner/v1\0");
const PROVISIONAL_LINEAGE_DOMAIN = new TextEncoder().encode(
  "convex-crdt/provisional-field-lineage/v1\0",
);
const AUTHENTICATED_IDENTITY_DOMAIN = new TextEncoder().encode(
  "convex-crdt/authenticated-identity/v1\0",
);

declare const IDENTITY_BRAND: unique symbol;
type IdentityBytes<Name extends string> = Readonly<Uint8Array> & {
  readonly [IDENTITY_BRAND]: Name;
};

export type ActorId = IdentityBytes<"ActorId">;
export type EncodedGroupId = IdentityBytes<"EncodedGroupId">;
export type EncodedOperationId = IdentityBytes<"EncodedOperationId">;
export type EncodedScalarId = IdentityBytes<"EncodedScalarId">;
export type OuterOwnerV1 = string & { readonly [IDENTITY_BRAND]: "OuterOwnerV1" };
export type ProvisionalFieldLineage = string & {
  readonly [IDENTITY_BRAND]: "ProvisionalFieldLineage";
};
export type IdentityKeyV1 = string & { readonly [IDENTITY_BRAND]: "IdentityKeyV1" };

export type IdentityErrorCode =
  | "counterExhausted"
  | "counterOverflow"
  | "entropyUnavailable"
  | "fieldTooLong"
  | "invalidLength"
  | "insertOrdinalOverflow"
  | "mutationIdTooLong"
  | "nonCanonicalText"
  | "ordinalOverflow"
  | "replayIdTooLong"
  | "scalarOffsetOverflow"
  | "tableTooLong"
  | "tokenIdentifierTooLong"
  | "zeroActor";

export class IdentityError extends TypeError {
  constructor(
    readonly code: IdentityErrorCode,
    message: string,
  ) {
    super(message);
    this.name = "IdentityError";
  }
}

export type GroupIdentity = { actorId: ActorId; counter: bigint };
export type OperationIdentity = GroupIdentity & { ordinal: number };
export type ScalarIdentity = OperationIdentity & { scalarOffset: number };
export type Fingerprint = Readonly<{ length: number; digest: Uint8Array }>;
export type CounterReservation = Readonly<{ counter: bigint; nextCounter: bigint | null }>;
export type RetryClassification = "duplicate" | "identityConflict" | "staleEpoch" | "unseen";

export type SettledIdentity = Readonly<{
  fingerprint: Fingerprint;
  outerOwner: OuterOwnerV1;
}>;

function fail(code: IdentityErrorCode, message: string): never {
  throw new IdentityError(code, message);
}

function exact(bytes: Readonly<Uint8Array>, length: number): void {
  if (bytes.length !== length) fail("invalidLength", `identity must be exactly ${length} bytes`);
}

function isZero(bytes: Readonly<Uint8Array>): boolean {
  return bytes.every((byte) => byte === 0);
}

function checkedActor(bytes: Readonly<Uint8Array>): ActorId {
  exact(bytes, ACTOR_BYTES);
  if (isZero(bytes)) fail("zeroActor", "actorId must not be all-zero");
  return bytes.slice() as ActorId;
}

function checkedCounter(value: bigint): bigint {
  if (value < 0n || value > MAX_U64) fail("counterOverflow", "counter does not fit u64");
  return value;
}

function checkedOrdinal(value: number): number {
  if (!Number.isInteger(value) || value < 0 || value > MAX_OPERATION_ORDINAL) {
    fail("ordinalOverflow", "ordinal does not fit u8");
  }
  return value;
}

function checkedScalarOffset(value: number): number {
  if (!Number.isInteger(value) || value < 0 || value > MAX_SCALAR_OFFSET) {
    fail("scalarOffsetOverflow", "scalar offset exceeds the v1 text-operation limit");
  }
  return value;
}

function checkedInsertOrdinal(value: number): number {
  if (!Number.isInteger(value) || value < 0 || value > 0xffff_ffff) {
    fail("insertOrdinalOverflow", "insert ordinal does not fit u32");
  }
  return value;
}

function decodeIdentityKey(value: IdentityKeyV1): Uint8Array {
  if (!/^ik1_[0-9a-f]{64}$/.test(value)) {
    fail("nonCanonicalText", "identity key is not canonical ik1 text");
  }
  return fromHex(value.slice(4));
}

function boundedUtf8(
  value: string,
  maximum: number,
  code: IdentityErrorCode,
  message: string,
): Uint8Array {
  const bytes = new TextEncoder().encode(value);
  if (bytes.length > maximum) fail(code, message);
  return bytes;
}

export function encodeActor(actorId: Readonly<Uint8Array>): ActorId {
  return checkedActor(actorId);
}

export function decodeActor(bytes: Readonly<Uint8Array>): ActorId {
  return checkedActor(bytes);
}

export function encodeGroupId(identity: GroupIdentity): EncodedGroupId {
  const output = new Uint8Array(GROUP_BYTES);
  output.set(checkedActor(identity.actorId));
  new DataView(output.buffer).setBigUint64(ACTOR_BYTES, checkedCounter(identity.counter));
  return output as EncodedGroupId;
}

export function decodeGroupId(bytes: Readonly<Uint8Array>): GroupIdentity {
  exact(bytes, GROUP_BYTES);
  const copy = Uint8Array.from(bytes);
  return {
    actorId: checkedActor(copy.subarray(0, ACTOR_BYTES)),
    counter: new DataView(copy.buffer).getBigUint64(ACTOR_BYTES),
  };
}

export function encodeOperationId(identity: OperationIdentity): EncodedOperationId {
  const output = new Uint8Array(OPERATION_BYTES);
  output.set(encodeGroupId(identity));
  output[GROUP_BYTES] = checkedOrdinal(identity.ordinal);
  return output as EncodedOperationId;
}

export function decodeOperationId(bytes: Readonly<Uint8Array>): OperationIdentity {
  exact(bytes, OPERATION_BYTES);
  const copy = Uint8Array.from(bytes);
  return {
    ...decodeGroupId(copy.subarray(0, GROUP_BYTES)),
    ordinal: copy[GROUP_BYTES]!,
  };
}

export function encodeScalarId(identity: ScalarIdentity): EncodedScalarId {
  const output = new Uint8Array(SCALAR_BYTES);
  output.set(encodeOperationId(identity));
  new DataView(output.buffer).setUint16(
    OPERATION_BYTES,
    checkedScalarOffset(identity.scalarOffset),
  );
  return output as EncodedScalarId;
}

export function decodeScalarId(bytes: Readonly<Uint8Array>): ScalarIdentity {
  exact(bytes, SCALAR_BYTES);
  const copy = Uint8Array.from(bytes);
  const scalarOffset = new DataView(copy.buffer).getUint16(OPERATION_BYTES);
  return {
    ...decodeOperationId(copy.subarray(0, OPERATION_BYTES)),
    scalarOffset: checkedScalarOffset(scalarOffset),
  };
}

export function hex(bytes: Readonly<Uint8Array>): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

export function fromHex(value: string): Uint8Array {
  if (!/^(?:[0-9a-f]{2})*$/.test(value)) fail("nonCanonicalText", "hex is not canonical");
  const output = new Uint8Array(value.length / 2);
  for (let index = 0; index < output.length; index += 1) {
    output[index] = Number.parseInt(value.slice(index * 2, index * 2 + 2), 16);
  }
  return output;
}

export function actorText(actorId: Readonly<Uint8Array>): string {
  return `a1_${hex(checkedActor(actorId))}`;
}

export function groupText(identity: GroupIdentity): string {
  return `g1_${hex(checkedActor(identity.actorId))}_${checkedCounter(identity.counter).toString(16).padStart(16, "0")}`;
}

export function operationText(identity: OperationIdentity): string {
  return `o1_${hex(checkedActor(identity.actorId))}_${checkedCounter(identity.counter).toString(16).padStart(16, "0")}_${checkedOrdinal(identity.ordinal).toString(16).padStart(2, "0")}`;
}

function parseActorPart(value: string): ActorId {
  if (!/^[0-9a-f]{32}$/.test(value)) fail("nonCanonicalText", "actorId text is not canonical");
  return checkedActor(fromHex(value));
}

function parseCounterPart(value: string): bigint {
  if (!/^[0-9a-f]+$/.test(value)) fail("nonCanonicalText", "counter text is not lowercase hex");
  const counter = BigInt(`0x${value}`);
  checkedCounter(counter);
  if (value.length !== 16) fail("nonCanonicalText", "counter text must be 16 hex digits");
  return counter;
}

function parseOrdinalPart(value: string): number {
  if (!/^[0-9a-f]+$/.test(value)) fail("nonCanonicalText", "ordinal text is not lowercase hex");
  const ordinal = Number.parseInt(value, 16);
  checkedOrdinal(ordinal);
  if (value.length !== 2) fail("nonCanonicalText", "ordinal text must be two hex digits");
  return ordinal;
}

export function parseActorText(value: string): ActorId {
  const parts = value.split("_");
  if (parts.length !== 2 || parts[0] !== "a1") {
    fail("nonCanonicalText", "actorId prefix is invalid");
  }
  return parseActorPart(parts[1]!);
}

export function parseGroupText(value: string): GroupIdentity {
  const parts = value.split("_");
  if (parts.length !== 3 || parts[0] !== "g1") fail("nonCanonicalText", "group prefix is invalid");
  return { actorId: parseActorPart(parts[1]!), counter: parseCounterPart(parts[2]!) };
}

export function parseOperationText(value: string): OperationIdentity {
  const parts = value.split("_");
  if (parts.length !== 4 || parts[0] !== "o1") {
    fail("nonCanonicalText", "operation prefix is invalid");
  }
  return {
    actorId: parseActorPart(parts[1]!),
    counter: parseCounterPart(parts[2]!),
    ordinal: parseOrdinalPart(parts[3]!),
  };
}

export function compareBytes(left: Readonly<Uint8Array>, right: Readonly<Uint8Array>): number {
  const length = Math.min(left.length, right.length);
  for (let index = 0; index < length; index += 1) {
    const difference = left[index]! - right[index]!;
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}

export async function fingerprint(bytes: Readonly<Uint8Array>): Promise<Fingerprint> {
  if (bytes.length > 0xffff_ffff) fail("invalidLength", "fingerprint length does not fit u32");
  const input = new Uint8Array(FINGERPRINT_DOMAIN.length + 4 + bytes.length);
  input.set(FINGERPRINT_DOMAIN);
  new DataView(input.buffer).setUint32(FINGERPRINT_DOMAIN.length, bytes.length);
  input.set(bytes, FINGERPRINT_DOMAIN.length + 4);
  return {
    length: bytes.length,
    digest: new Uint8Array(await crypto.subtle.digest("SHA-256", input)),
  };
}

export async function deriveOuterOwner(input: {
  identityKey: IdentityKeyV1;
  replayId: string;
}): Promise<OuterOwnerV1> {
  const identityKey = decodeIdentityKey(input.identityKey);
  const replayId = boundedUtf8(
    input.replayId,
    REPLAY_ID_BYTES_MAX,
    "replayIdTooLong",
    "replayId exceeds 128 UTF-8 bytes",
  );
  const preimage = new Uint8Array(
    OUTER_OWNER_DOMAIN.length + IDENTITY_KEY_BYTES + 4 + replayId.length,
  );
  let offset = 0;
  preimage.set(OUTER_OWNER_DOMAIN, offset);
  offset += OUTER_OWNER_DOMAIN.length;
  preimage.set(identityKey, offset);
  offset += IDENTITY_KEY_BYTES;
  new DataView(preimage.buffer).setUint32(offset, replayId.length);
  offset += 4;
  preimage.set(replayId, offset);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", preimage));
  return `oo1_${hex(digest)}` as OuterOwnerV1;
}

export async function deriveIdentityKey(tokenIdentifier: string): Promise<IdentityKeyV1> {
  const token = boundedUtf8(
    tokenIdentifier,
    TOKEN_IDENTIFIER_BYTES_MAX,
    "tokenIdentifierTooLong",
    "tokenIdentifier exceeds 1024 UTF-8 bytes",
  );
  const preimage = new Uint8Array(AUTHENTICATED_IDENTITY_DOMAIN.length + 4 + token.length);
  preimage.set(AUTHENTICATED_IDENTITY_DOMAIN);
  new DataView(preimage.buffer).setUint32(AUTHENTICATED_IDENTITY_DOMAIN.length, token.length);
  preimage.set(token, AUTHENTICATED_IDENTITY_DOMAIN.length + 4);
  const raw = new Uint8Array(await crypto.subtle.digest("SHA-256", preimage));
  return `ik1_${hex(raw)}` as IdentityKeyV1;
}

export async function deriveProvisionalFieldLineage(input: {
  identityKey: IdentityKeyV1;
  mutationId: string;
  insertOrdinal: number;
  table: string;
  field: string;
}): Promise<ProvisionalFieldLineage> {
  const identityKey = decodeIdentityKey(input.identityKey);
  const insertOrdinal = checkedInsertOrdinal(input.insertOrdinal);
  const mutationId = boundedUtf8(
    input.mutationId,
    MUTATION_ID_BYTES_MAX,
    "mutationIdTooLong",
    "mutationId exceeds 128 UTF-8 bytes",
  );
  const table = boundedUtf8(
    input.table,
    TABLE_BYTES_MAX,
    "tableTooLong",
    "table exceeds 128 UTF-8 bytes",
  );
  const field = boundedUtf8(
    input.field,
    FIELD_BYTES_MAX,
    "fieldTooLong",
    "field exceeds 1024 UTF-8 bytes",
  );
  const preimage = new Uint8Array(
    PROVISIONAL_LINEAGE_DOMAIN.length +
      IDENTITY_KEY_BYTES +
      4 +
      mutationId.length +
      4 +
      4 +
      table.length +
      4 +
      field.length,
  );
  const view = new DataView(preimage.buffer);
  let offset = 0;
  preimage.set(PROVISIONAL_LINEAGE_DOMAIN, offset);
  offset += PROVISIONAL_LINEAGE_DOMAIN.length;
  preimage.set(identityKey, offset);
  offset += IDENTITY_KEY_BYTES;
  view.setUint32(offset, mutationId.length);
  offset += 4;
  preimage.set(mutationId, offset);
  offset += mutationId.length;
  view.setUint32(offset, insertOrdinal);
  offset += 4;
  view.setUint32(offset, table.length);
  offset += 4;
  preimage.set(table, offset);
  offset += table.length;
  view.setUint32(offset, field.length);
  offset += 4;
  preimage.set(field, offset);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", preimage));
  return `pf1_${hex(digest)}` as ProvisionalFieldLineage;
}

export function equalFingerprint(left: Fingerprint, right: Fingerprint): boolean {
  return left.length === right.length && compareBytes(left.digest, right.digest) === 0;
}

export async function classifyRetry(input: {
  settled?: SettledIdentity;
  canonicalBytes: Readonly<Uint8Array>;
  outerOwner: OuterOwnerV1;
  authoredEpoch: bigint;
  activeEpoch: bigint;
}): Promise<RetryClassification> {
  if (input.settled !== undefined) {
    if (input.settled.outerOwner !== input.outerOwner) return "identityConflict";
    const attempted = await fingerprint(input.canonicalBytes);
    return equalFingerprint(input.settled.fingerprint, attempted)
      ? "duplicate"
      : "identityConflict";
  }
  return input.authoredEpoch === input.activeEpoch ? "unseen" : "staleEpoch";
}

export function mintActor(fill: (actorId: Uint8Array) => void): ActorId {
  for (let attempt = 0; attempt < ACTOR_MINT_ATTEMPTS; attempt += 1) {
    const actorId = new Uint8Array(ACTOR_BYTES);
    fill(actorId);
    if (!isZero(actorId)) return actorId as ActorId;
  }
  return fail("entropyUnavailable", "entropy source produced only forbidden zero actor ids");
}

export function reserveGroupCounter(nextCounter: bigint | null): CounterReservation {
  if (nextCounter === null) return fail("counterExhausted", "actor counter is exhausted");
  const counter = checkedCounter(nextCounter);
  return { counter, nextCounter: counter === MAX_U64 ? null : counter + 1n };
}
