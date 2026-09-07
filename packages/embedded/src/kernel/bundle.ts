/**
 * The `CBND/v1` replay bundle: the custom-CRDT portion of one outer application mutation.
 *
 * A frame carries members in official application order, each naming a field lineage and one
 * complete `CGRP/v1` group. The decoder derives `FieldLineageKey` and the causal scope itself and
 * accepts neither from the caller (`law:crdt-native-schema-v1`), because a caller-supplied lineage
 * would let a group be filed against a field it was not authored for.
 */

import { decodeGroupPrelude, GROUP_PRELUDE_BYTES } from "./codec.js";
import { readOperation } from "./operation.js";
import { ByteReader, Refusal, refuse } from "./value.js";

const MAGIC = Uint8Array.of(0x43, 0x42, 0x4e, 0x44); // "CBND"
const VERSION = 1;
/** magic 4 || version 1 || declaredBytes 4 || memberCount 2 */
export const BUNDLE_HEADER_BYTES = 11;

const LINEAGE_FINAL = 0x00;
const LINEAGE_PROVISIONAL = 0x01;
const PROVISIONAL_DIGEST_BYTES = 32;

/** Codec-one admission bounds. A group above its own ceiling is refused before publication. */
const MAX_MEMBERS = 256;
const MAX_OPERATIONS = 1024;
const MAX_RAW_GROUP_BYTES = 1_048_576;
const MAX_FIELD_LINEAGES = 64;
const MAX_FRAME_BYTES = 1_379_083;
const MAX_GROUP_BYTES = 262_144;
const MAX_TABLE_BYTES = 128;
const MAX_HOSTED_ROW_ID_BYTES = 128;
const MAX_FIELD_BYTES = 1024;

export type BundleMember = {
  readonly lineageKeyHex: string;
  readonly scopeHex: string;
  readonly groupIdHex: string;
  readonly groupBytes: number;
  readonly operations: number;
};

export type BundleResult =
  | {
      readonly status: "valid";
      readonly fingerprintHex: string;
      readonly members: readonly BundleMember[];
    }
  | { readonly status: "rejected"; readonly code: string };

const encoder = new TextEncoder();

const hex = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const concat = (...parts: readonly Uint8Array[]): Uint8Array => {
  const total = parts.reduce((sum, part) => sum + part.length, 0);
  const output = new Uint8Array(total);
  let at = 0;
  for (const part of parts) {
    output.set(part, at);
    at += part.length;
  }
  return output;
};

const digest = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

/**
 * `SHA256(domain || kind || bodyLength || body)`, where a final lineage's body independently frames
 * its table, row id, and field. Framing each part is what keeps `a|bc` and `ab|c` distinct.
 */
const fieldLineageKey = async (kind: number, body: Uint8Array): Promise<Uint8Array> =>
  digest(
    concat(
      encoder.encode("convex-crdt/field-lineage-key/v1\0"),
      Uint8Array.of(kind),
      u32(body.length),
      body,
    ),
  );

type Lineage = { readonly kind: number; readonly body: Uint8Array };

const readLineage = (reader: ByteReader): Lineage => {
  const kind = reader.byte();
  if (kind === LINEAGE_PROVISIONAL) {
    return { kind, body: reader.take(PROVISIONAL_DIGEST_BYTES) };
  }
  if (kind !== LINEAGE_FINAL) refuse("unknownTag");
  const table = reader.take(reader.vu32());
  const hostedRowId = reader.take(reader.vu32());
  const field = reader.take(reader.vu32());
  if (
    table.length > MAX_TABLE_BYTES ||
    hostedRowId.length > MAX_HOSTED_ROW_ID_BYTES ||
    field.length > MAX_FIELD_BYTES
  ) {
    refuse("limitExceeded");
  }
  return {
    kind,
    body: concat(
      u32(table.length),
      table,
      u32(hostedRowId.length),
      hostedRowId,
      u32(field.length),
      field,
    ),
  };
};

/**
 * Decodes one bundle frame.
 *
 * A member's own failure is reported under a `group:` prefix, so a fault inside a group is never
 * mistaken for a fault in the frame that carried it. Repeating a `(lineage, groupId)` with the same
 * bytes is a duplicate; repeating it with different bytes is an identity conflict, and the two are
 * separated because only the second means two different groups claimed one identity.
 */
export async function decodeBundle(frame: Uint8Array): Promise<BundleResult> {
  try {
    if (frame.length > MAX_FRAME_BYTES) refuse("limitExceeded");
    const reader = new ByteReader(frame);
    const magic = reader.take(MAGIC.length);
    if (MAGIC.some((byte, index) => magic[index] !== byte)) refuse("invalidMagic");
    if (reader.byte() !== VERSION) refuse("unsupportedVersion");
    const declaredBytes = reader.take(4).reduce((value, byte) => value * 256 + byte, 0);
    if (declaredBytes !== frame.length) refuse("declaredLengthMismatch");
    const memberCount = (reader.byte() << 8) + reader.byte();
    if (memberCount === 0) refuse("emptyBundle");
    if (memberCount > MAX_MEMBERS) refuse("limitExceeded");

    const members: BundleMember[] = [];
    const seen = new Map<string, string>();
    const lineages = new Set<string>();
    let rawGroupBytes = 0;
    let operations = 0;

    for (let index = 0; index < memberCount; index += 1) {
      const lineage = readLineage(reader);
      const lineageKey = await fieldLineageKey(lineage.kind, lineage.body);
      const lineageKeyHex = hex(lineageKey);
      lineages.add(lineageKeyHex);
      if (lineages.size > MAX_FIELD_LINEAGES) refuse("limitExceeded");

      const groupBytesLength = reader.take(4).reduce((value, byte) => value * 256 + byte, 0);
      if (groupBytesLength > MAX_GROUP_BYTES) refuse("group:limitExceeded");
      const groupBytes = reader.take(groupBytesLength);
      rawGroupBytes += groupBytesLength;
      if (rawGroupBytes > MAX_RAW_GROUP_BYTES) refuse("limitExceeded");

      // The length is derived from the framed member and compared, never accepted as a meter.
      const prelude = decodeGroupPrelude(groupBytes, groupBytesLength);
      if (prelude.status === "rejected") refuse(`group:${prelude.code}`);

      // Operations are concatenated, so the body is read by decoding exactly the declared count
      // and then requiring the reader to be spent; a surplus byte belongs to no operation.
      const body = new ByteReader(groupBytes.subarray(GROUP_PRELUDE_BYTES));
      try {
        for (let ordinal = 0; ordinal < prelude.operationCount; ordinal += 1) readOperation(body);
      } catch (error) {
        if (error instanceof Refusal) refuse(`group:${error.code}`);
        throw error;
      }
      if (!body.exhausted) refuse("group:trailingBytes");
      operations += prelude.operationCount;
      if (operations > MAX_OPERATIONS) refuse("limitExceeded");

      const epoch = groupBytes.subarray(GROUP_PRELUDE_BYTES - 42, GROUP_PRELUDE_BYTES - 34);
      const identity = `${lineageKeyHex}:${prelude.groupIdHex}`;
      const bytesHex = hex(groupBytes);
      const previous = seen.get(identity);
      if (previous !== undefined)
        refuse(previous === bytesHex ? "duplicateMember" : "identityConflict");
      seen.set(identity, bytesHex);

      members.push({
        lineageKeyHex,
        scopeHex: `${lineageKeyHex}${hex(epoch)}`,
        groupIdHex: prelude.groupIdHex,
        groupBytes: groupBytesLength,
        operations: prelude.operationCount,
      });
    }
    if (!reader.exhausted) refuse("trailingBytes");

    const fingerprint = await digest(
      concat(encoder.encode("convex-crdt/bundle-fingerprint/v1\0"), u32(frame.length), frame),
    );
    return { status: "valid", fingerprintHex: hex(fingerprint), members };
  } catch (error) {
    if (error instanceof Refusal) return { status: "rejected", code: error.code };
    throw error;
  }
}
