/**
 * The materialized-change journal's cursor.
 *
 * A cursor here is not a handle onto a snapshot the binding is holding open. It is a self-contained
 * statement of where a reader got to, sealed so it cannot be edited, and the journal it resumes is a
 * derived local cache with its own automatic retention. That is what lets an adapter persist a
 * cursor across a reload without the binding retaining an unbounded view of state nothing else
 * still holds: if the journal has trimmed past it, the cursor restarts a finite baseline rather
 * than resuming a gap.
 *
 * It is scoped to one local replica and one field lineage, deliberately not to an epoch: a restore
 * changes what the field holds but not who is reading it, and a reader that had to start over on
 * every restore would re-emit the whole document as new (`law:crdt-binding-recovery`).
 *
 * The seal is a MAC rather than a digest because the key is local and secret. A digest would let
 * anything that could read a cursor also mint one, and a cursor names a journal position the
 * binding will then trust.
 */

import { sha256 } from "./hash.js";
import { concat, hex } from "./identity.js";
import { base64url } from "./token.js";

const encoder = new TextEncoder();

const MAGIC = encoder.encode("CCCH");
const VERSION = 0x01;
const REPLICA_BYTES = 16;
const DIGEST_BYTES = 32;

export const CHANGE_CURSOR_MAX_BYTES = 256;
export const MATERIALIZED_KEY_MAX_BYTES = 64;

/** The journal's automatic retention and page bounds (`law:crdt-binding-recovery`). */
export const CHANGE_LIMITS = {
  pageItems: 64,
  versionItems: 256,
  versionBytes: 262_144,
  retainedVersions: 1_024,
  retainedBytes: 8_388_608,
  ownerDepth: 64,
  cursorBytes: CHANGE_CURSOR_MAX_BYTES,
} as const;

export type ChangePhase =
  /** Walking the finite stable-key baseline captured at `highWater`. */
  | { readonly phase: "baseline"; readonly version: bigint; readonly key: Uint8Array | null }
  /** Reading retained versions after the baseline's high-water mark. */
  | { readonly phase: "steady"; readonly version: bigint; readonly ordinal: number };

export type ChangeCursorRejection =
  | "empty"
  | "malformedCursor"
  | "oversized"
  | "unknownPhase"
  | "badSeal"
  | "wrongReplica"
  | "wrongLineage"
  | "trailingBytes"
  | "oversizedKey";

export class ChangeCursorError extends Error {
  constructor(
    readonly rejection: ChangeCursorRejection,
    detail?: string,
  ) {
    super(detail === undefined ? rejection : `${rejection}: ${detail}`);
    this.name = "ChangeCursorError";
  }
}

function refuse(rejection: ChangeCursorRejection, detail?: string): never {
  throw new ChangeCursorError(rejection, detail);
}

const u8 = (value: number): Uint8Array => Uint8Array.of(value);

const u16be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value, false);
  return bytes;
};

const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

/**
 * The lineage travels as a length and a digest rather than as itself.
 *
 * A field lineage is an application-chosen string of no bounded length, and a cursor has a 256-byte
 * ceiling; carrying the lineage would make one blow the other. The length is hashed alongside it so
 * two lineages cannot collide by one being a prefix of the other's encoding.
 */
export const changeLineageHash = async (fieldLineage: string): Promise<Uint8Array> => {
  const utf8 = encoder.encode(fieldLineage);
  return sha256(
    concat(encoder.encode("convex-crdt/change-lineage/v1\0"), u32be(utf8.length), utf8),
  );
};

const seal = async (cursorKey: Uint8Array, payload: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) throw new Error("the CRDT kernel requires crypto.subtle for HMAC");
  const key = await subtle.importKey(
    "raw",
    cursorKey.slice().buffer as ArrayBuffer,
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const data = concat(encoder.encode("convex-crdt/change-cursor-seal/v1\0"), payload);
  return new Uint8Array(await subtle.sign("HMAC", key, data.slice().buffer as ArrayBuffer));
};

export type ChangeScope = {
  /** The durable random local-replica identity; never an application argument. */
  readonly replicaId: Uint8Array;
  readonly lineageLength: number;
  readonly lineageHash: Uint8Array;
  /** The durable local secret created with the replica. A copied database keeps it; a fresh one does not. */
  readonly cursorKey: Uint8Array;
};

const payloadOf = (scope: ChangeScope, at: ChangePhase): Uint8Array => {
  const head = concat(
    MAGIC,
    u8(VERSION),
    scope.replicaId,
    u32be(scope.lineageLength),
    scope.lineageHash,
  );
  if (at.phase === "baseline") {
    const key =
      at.key === null || at.key.length === 0
        ? u8(0x00)
        : concat(u8(0x01), u8(at.key.length), at.key);
    if (at.key !== null && at.key.length > MATERIALIZED_KEY_MAX_BYTES) {
      refuse("oversizedKey", `${at.key.length} bytes`);
    }
    return concat(head, u8(0x00), u64be(at.version), key);
  }
  return concat(head, u8(0x01), u64be(at.version), u16be(at.ordinal));
};

export const encodeChangeCursor = async (scope: ChangeScope, at: ChangePhase): Promise<string> => {
  const payload = payloadOf(scope, at);
  const cursor = base64url(concat(payload, await seal(scope.cursorKey, payload)));
  if (encoder.encode(cursor).length > CHANGE_CURSOR_MAX_BYTES) {
    refuse("oversized", `${cursor.length} characters`);
  }
  return cursor;
};

/** Unpadded base64url, refusing any spelling the encoder would not have produced. */
const decodeBase64url = (text: string): Uint8Array => {
  if (!/^[A-Za-z0-9_-]+$/u.test(text)) refuse("malformedCursor", "not base64url");
  const padded = text.replaceAll("-", "+").replaceAll("_", "/");
  const bytes = Uint8Array.from(
    globalThis.atob(padded + "=".repeat((4 - (padded.length % 4)) % 4)),
    (character) => character.codePointAt(0)!,
  );
  if (base64url(bytes) !== text) refuse("malformedCursor", "noncanonical base64url");
  return bytes;
};

/**
 * Resume a cursor against the replica and lineage being asked to serve it.
 *
 * The seal is verified before anything is read out of the payload. A payload that has been edited
 * is not a cursor from a different replica or a different lineage — it is not a cursor at all, and
 * reporting the narrower failure would describe fields an attacker chose.
 */
export const decodeChangeCursor = async (
  cursor: string,
  scope: ChangeScope,
): Promise<ChangePhase> => {
  if (cursor.length === 0) refuse("empty");
  if (encoder.encode(cursor).length > CHANGE_CURSOR_MAX_BYTES) refuse("oversized");
  const bytes = decodeBase64url(cursor);
  const fixed = MAGIC.length + 1 + REPLICA_BYTES + 4 + DIGEST_BYTES;
  if (bytes.length < fixed + 1 + DIGEST_BYTES) refuse("malformedCursor", "too short");

  const payload = bytes.subarray(0, bytes.length - DIGEST_BYTES);
  const carried = bytes.subarray(bytes.length - DIGEST_BYTES);
  if (hex(await seal(scope.cursorKey, payload)) !== hex(carried)) refuse("badSeal");

  if (MAGIC.some((byte, index) => payload[index] !== byte)) refuse("malformedCursor", "magic");
  if (payload[MAGIC.length] !== VERSION) refuse("malformedCursor", "version");

  const replica = payload.subarray(MAGIC.length + 1, MAGIC.length + 1 + REPLICA_BYTES);
  if (hex(replica) !== hex(scope.replicaId)) refuse("wrongReplica");

  const view = new DataView(payload.slice().buffer);
  const lengthAt = MAGIC.length + 1 + REPLICA_BYTES;
  if (view.getUint32(lengthAt, false) !== scope.lineageLength) refuse("wrongLineage", "length");
  const digest = payload.subarray(lengthAt + 4, lengthAt + 4 + DIGEST_BYTES);
  if (hex(digest) !== hex(scope.lineageHash)) refuse("wrongLineage");

  const phaseTag = payload[fixed]!;
  const version = view.getBigUint64(fixed + 1, false);
  if (phaseTag === 0x00) {
    const keyTag = payload[fixed + 9];
    if (keyTag === 0x00) {
      if (payload.length !== fixed + 10) refuse("trailingBytes");
      return { phase: "baseline", version, key: null };
    }
    if (keyTag !== 0x01) refuse("malformedCursor", "baseline key tag");
    const length = payload[fixed + 10]!;
    if (length === 0) refuse("malformedCursor", "an empty key is spelled by the absent tag");
    if (length > MATERIALIZED_KEY_MAX_BYTES) refuse("oversizedKey", `${length} bytes`);
    if (payload.length !== fixed + 11 + length) refuse("trailingBytes");
    return { phase: "baseline", version, key: payload.subarray(fixed + 11).slice() };
  }
  if (phaseTag !== 0x01) refuse("unknownPhase", `tag ${phaseTag}`);
  if (payload.length !== fixed + 11) refuse("trailingBytes");
  return { phase: "steady", version, ordinal: view.getUint16(fixed + 9, false) };
};

export type VersionItem = {
  /** The container this change belongs to, and the owner path that reaches it. */
  readonly container: string;
  readonly bytes: number;
};

/**
 * What a version publishes once its own bounds are applied.
 *
 * A version that would exceed either bound is replaced, per affected container, by a single
 * `reset` — the adapter is told to re-read that container rather than handed a delta. The
 * alternative would be to reject the group, and that is not on the table: the group is a valid CRDT
 * settlement that has already been accepted, and a journal is a derived local cache. A cache that
 * could refuse settled data would make a local convenience into a correctness boundary.
 *
 * Both tests are applied to the complete version before any row is written. Measuring as rows are
 * appended would leave a partially written version behind when the bound is crossed, and a version
 * is never split.
 */
export const publishVersion = (
  items: readonly VersionItem[],
):
  | { readonly kind: "items"; readonly items: readonly VersionItem[] }
  | {
      readonly kind: "reset";
      readonly containers: readonly string[];
    } => {
  const bytes = items.reduce((total, item) => total + item.bytes, 0);
  if (items.length <= CHANGE_LIMITS.versionItems && bytes <= CHANGE_LIMITS.versionBytes) {
    return { kind: "items", items };
  }
  // One reset per affected container, in the order those containers first appear, so two replicas
  // publishing the same overflowing version publish the same thing.
  return { kind: "reset", containers: [...new Set(items.map((item) => item.container))] };
};

export type RetainedVersion = { readonly version: bigint; readonly bytes: number };

/**
 * The floor the journal trims to when it publishes its newest version.
 *
 * It keeps the smallest complete suffix that fits both bounds, and it always keeps the newest
 * version whole — even when that version alone exceeds the byte bound. Trimming it would leave the
 * journal unable to describe its own most recent state, and a cursor at the newest version would
 * have nowhere to resume; an oversized version is better carried than lost.
 *
 * Versions are never partially retained. A half-kept version would let a reader resume into the
 * middle of one transition and see a state no replica was ever in.
 */
export const retainedFloor = (versions: readonly RetainedVersion[]): bigint => {
  if (versions.length === 0) throw new Error("a journal always retains its newest version");
  const ordered = [...versions].sort((left, right) => (left.version < right.version ? -1 : 1));
  const newest = ordered[ordered.length - 1]!;
  let bytes = newest.bytes;
  let floor = newest.version;
  for (let index = ordered.length - 2; index >= 0; index -= 1) {
    const candidate = ordered[index]!;
    const count = ordered.length - index;
    if (count > CHANGE_LIMITS.retainedVersions) break;
    if (bytes + candidate.bytes > CHANGE_LIMITS.retainedBytes) break;
    bytes += candidate.bytes;
    floor = candidate.version;
  }
  return floor;
};
