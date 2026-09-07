/**
 * What one push costs, and which bound it crosses first.
 *
 * Nine meters, each bounding a different resource, and a push that crosses several is reported
 * against exactly one of them. The order is registered rather than incidental: a caller told its
 * push was too large in bytes can split it, while one told it had too many merge work units has to
 * understand the engine to act. Reporting the cheapest-to-understand cause first is the difference
 * between a limit a caller can work with and one they can only be surprised by.
 *
 * Every meter is derived from the push's own bytes, decoded. A caller-supplied count would let a
 * push declare itself small and then be large.
 */

import { decodeGroupPrelude, GROUP_PRELUDE_BYTES } from "./codec.js";
import { sha256 } from "./hash.js";
import { concat } from "./identity.js";
import { emptyWorkload, readOperation, type Workload } from "./operation.js";
import { ByteReader, Refusal } from "./value.js";

const encoder = new TextEncoder();

/** The order a crossed bound is reported in; earlier is reported ahead of later. */
export const PRECEDENCE = [
  "rawPushCrdtBytes",
  "groupsPerPush",
  "operationsPerPush",
  "distinctFieldsPerPush",
  "distinctContainersPerPush",
  "canonicalValueNodesPerPush",
  "referencedIdsPerPush",
  "textScalarsPerPush",
  "mergeWorkUnitsPerPush",
] as const;
export type Meter = (typeof PRECEDENCE)[number];

export type Metrics = Readonly<Record<Meter, number>>;

export type FieldLineage =
  | {
      readonly kind: "final";
      readonly table: string;
      readonly hostedRowId: string;
      readonly field: string;
    }
  | { readonly kind: "provisional"; readonly digestHex: string };

const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

const framed = (text: string): Uint8Array => {
  const utf8 = encoder.encode(text);
  return concat(u32be(utf8.length), utf8);
};

const hexBytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

/**
 * A field's lineage key.
 *
 * Each component of a final lineage is framed by its own UTF-8 byte length, so `a|bc` and `ab|c`
 * cannot collide — and the length is bytes rather than characters, which is what keeps an astral
 * scalar from being counted as one where it occupies four.
 */
export const fieldLineageKey = async (lineage: FieldLineage): Promise<Uint8Array> => {
  const body =
    lineage.kind === "final"
      ? concat(framed(lineage.table), framed(lineage.hostedRowId), framed(lineage.field))
      : hexBytes(lineage.digestHex);
  return sha256(
    concat(
      encoder.encode("convex-crdt/field-lineage-key/v1\0"),
      Uint8Array.of(lineage.kind === "final" ? 0 : 1),
      u32be(body.length),
      body,
    ),
  );
};

export type Member = { readonly fieldLineage: FieldLineage; readonly fullHex: string };

export type PushResult =
  | { readonly status: "valid"; readonly metrics: Metrics }
  | {
      readonly status: "rejected";
      readonly code: "limitExceeded";
      readonly meter: Meter;
      readonly metrics: Metrics;
    }
  | { readonly status: "rejected"; readonly code: string; readonly metrics?: Metrics };

/**
 * Meter one push by decoding it.
 *
 * A container is counted per field: the same dynamic identity under two lineages is two containers,
 * because they are two different pieces of state that cost two of everything to touch.
 *
 * Merge work counts every unit a merge actually performs — each value node, each container reached,
 * each operation, and each text scalar placed. The scalars are the reason it is a separate meter
 * rather than a function of the others: a push can sit inside every structural bound and still ask
 * the engine to place a hundred thousand characters, which costs what it costs.
 */
export const meterPush = async (members: readonly Member[]): Promise<Metrics> => {
  let rawPushCrdtBytes = 0;
  let operations = 0;
  let valueNodes = 0;
  let referencedIds = 0;
  let textScalars = 0;
  let mergeWork = 0;
  const fields = new Set<string>();
  const containers = new Set<string>();

  for (const member of members) {
    const bytes = hexBytes(member.fullHex);
    rawPushCrdtBytes += bytes.length;
    const lineage = Array.from(await fieldLineageKey(member.fieldLineage), (byte) =>
      byte.toString(16).padStart(2, "0"),
    ).join("");
    fields.add(lineage);

    const prelude = decodeGroupPrelude(bytes, bytes.length);
    if (prelude.status !== "valid") throw new Error(`CGRP/v1 ${prelude.code}`);
    const reader = new ByteReader(bytes.subarray(GROUP_PRELUDE_BYTES));
    const work: Workload = emptyWorkload();
    for (let ordinal = 0; ordinal < prelude.operationCount; ordinal += 1) {
      readOperation(reader, work);
    }
    operations += prelude.operationCount;
    valueNodes += work.valueNodes;
    referencedIds += work.referencedIds;
    textScalars += work.textScalars;
    for (const address of work.containers) containers.add(`${lineage}/${address}`);
    mergeWork += work.valueNodes + work.containers.size + prelude.operationCount + work.textScalars;
  }

  return {
    rawPushCrdtBytes,
    groupsPerPush: members.length,
    operationsPerPush: operations,
    distinctFieldsPerPush: fields.size,
    distinctContainersPerPush: containers.size,
    canonicalValueNodesPerPush: valueNodes,
    referencedIdsPerPush: referencedIds,
    textScalarsPerPush: textScalars,
    mergeWorkUnitsPerPush: mergeWork,
  };
};

export const classifyPush = async (
  members: readonly Member[],
  limits: Readonly<Record<string, number>>,
): Promise<PushResult> => {
  let metrics: Metrics;
  try {
    metrics = await meterPush(members);
  } catch (error) {
    if (error instanceof Refusal) return { status: "rejected", code: error.code };
    throw error;
  }
  for (const meter of PRECEDENCE) {
    const limit = limits[meter];
    if (limit !== undefined && metrics[meter] > limit) {
      return { status: "rejected", code: "limitExceeded", meter, metrics };
    }
  }
  return { status: "valid", metrics };
};
