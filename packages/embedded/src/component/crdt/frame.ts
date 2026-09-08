/**
 * The bridge between one canonical `CGRP/v1` frame and the merge engine's readable model.
 *
 * The kernel is two layers that never met: `codec`/`operation`/`author` read and write bytes, while
 * `merge`/`state`/`observe` evaluate a group whose identities are the text spellings
 * `actor:counter:ordinal`. A hosted verifier has bytes and needs the second, so this is where the
 * two are joined.
 *
 * Every spelling here is the one `crates/convex-crdt/src/wire.rs` produces, because the client and
 * the component must reach the same operations from the same frame: a divergence here is a group
 * that merges one way on the device that wrote it and another way in the hosted component.
 */

import { decodeGroupPrelude } from "../../kernel/codec.js";
import { decodeGroupOperations } from "../../kernel/author.js";
import type { ContainerKind, CrdtScalar, Group, Operation } from "../../kernel/merge.js";
import { CONTAINER_KINDS, type AuthoredOperation } from "../../kernel/operation.js";
import type { CrdtValue } from "../../kernel/value.js";

const ACTOR_BYTES = 16;
const GROUP_ID_BYTES = 24;
const OPERATION_ID_BYTES = 25;

/** The address the readable model gives a field's one reserved root container. */
export const ROOT = "";

const hex = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

const u64 = (bytes: Uint8Array): bigint => {
  let value = 0n;
  for (const byte of bytes) value = (value << 8n) | BigInt(byte);
  return value;
};

/** `actor:counter` — a group. */
const groupText = (bytes: Uint8Array): string =>
  `${hex(bytes.subarray(0, ACTOR_BYTES))}:${u64(bytes.subarray(ACTOR_BYTES, GROUP_ID_BYTES))}`;

/** `actor:counter:ordinal` — an operation, element, node, or position. */
export const operationText = (bytes: Uint8Array): string =>
  `${groupText(bytes.subarray(0, GROUP_ID_BYTES))}:${bytes[GROUP_ID_BYTES]}`;

/** `actor:counter:ordinal/offset` — one text scalar. */
const scalarText = (bytes: Uint8Array): string => {
  const offset = (bytes[OPERATION_ID_BYTES]! << 8) + bytes[OPERATION_ID_BYTES + 1]!;
  return `${operationText(bytes.subarray(0, OPERATION_ID_BYTES))}/${offset}`;
};

const address = (container: Uint8Array | null): string =>
  container === null ? ROOT : operationText(container);

const optionalOperation = (id: Uint8Array | null): string | null =>
  id === null ? null : operationText(id);

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/**
 * Standard base64, spelled out rather than taken from the host.
 *
 * `btoa` is not part of the UDF runtime's guaranteed surface, and a value that failed to render
 * would be a field that could not be read rather than a value that could not be encoded.
 */
const base64 = (bytes: Uint8Array): string => {
  let out = "";
  for (let at = 0; at < bytes.length; at += 3) {
    const triple = (bytes[at]! << 16) | ((bytes[at + 1] ?? 0) << 8) | (bytes[at + 2] ?? 0);
    const width = Math.min(3, bytes.length - at);
    out += BASE64[(triple >> 18) & 0x3f]! + BASE64[(triple >> 12) & 0x3f]!;
    out += width > 1 ? BASE64[(triple >> 6) & 0x3f]! : "=";
    out += width > 2 ? BASE64[triple & 0x3f]! : "=";
  }
  return out;
};

const float = (bits: bigint): number => {
  const view = new DataView(new ArrayBuffer(8));
  view.setBigUint64(0, bits, false);
  return view.getFloat64(0, false);
};

/**
 * One decoded value as the merge engine's scalar.
 *
 * A float keeps its raw bits alongside the number it denotes, because equality in a set is by bytes
 * and `+0` and `-0` are one number but two values. A container reference carries no kind on the
 * wire — the kind belongs to the container, not to every use of it — so it is spelled `text` here
 * exactly as the Rust decoder spells it, and nothing reads it.
 */
export const scalarOf = (value: CrdtValue): CrdtScalar => {
  switch (value.kind) {
    case "null":
      return { type: "null" };
    case "boolean":
      return { type: "boolean", value: value.value };
    case "string":
      return { type: "string", value: value.value };
    case "bigint":
      return { type: "bigint", value: value.value.toString(10) };
    case "number":
      return {
        type: "number",
        value: float(value.bits),
        bits: value.bits.toString(16).padStart(16, "0"),
      };
    case "bytes":
      return { type: "bytes", base64: base64(value.value) };
    case "container":
      return { type: "container", containerId: operationText(value.operationId), kind: "text" };
    case "array":
      return { type: "array", items: value.items.map(scalarOf) };
    case "object":
      return {
        type: "object",
        entries: value.entries.map((entry) => ({ key: entry.key, value: scalarOf(entry.value) })),
      };
  }
};

const utf8 = new TextDecoder("utf-8", { fatal: true });

const text = (bytes: Uint8Array): string => utf8.decode(bytes);

const affinityOf = (bits: number) => ({
  start: (bits & 0b10) === 0 ? "fixed" : "expand",
  end: (bits & 0b01) === 0 ? "fixed" : "expand",
});

/**
 * One authored operation as the readable model's operation.
 *
 * The identity is assigned from the group and the ordinal rather than read from the payload: an
 * operation's name is where it sits in the group that carried it, and a payload-chosen one could
 * claim an ordinal another operation already spent.
 */
/**
 * Point each `container.create` at the operation that publishes its ref, and at where inside that
 * operation's value it sits.
 *
 * `law:crdt-container-ref`: a create "accepts no owner path: the engine derives the owner operation
 * and canonical path from exactly one publication of that ref in the same group". The frame carries
 * only the kind, so the owner has to be recovered here. Left naming itself, a create can never
 * activate — activation asks whether the owner is a materialized winner among some container's
 * operations, and a create belongs to no container, so every dynamic container stays inert.
 *
 * Zero or several publications leave the create naming itself. The law rejects the whole group for
 * that; refusing here would reject frames this decoder has always accepted, and the container stays
 * inactive either way. The mirror of `derive_container_owners` in `crates/convex-crdt/src/wire.rs`
 * — the two decoders have to agree, or a client and the component read one frame differently.
 */
const withDerivedOwners = (operations: readonly Operation[]): Operation[] => {
  const derived = [...operations];
  for (const [index, operation] of derived.entries()) {
    if (operation.type !== "containerCreate") continue;
    let found: { operationId: string; path: ValuePath } | undefined;
    let publications = 0;
    for (const candidate of derived) {
      const value = publishedValue(candidate);
      if (value === undefined) continue;
      const path: ValuePath = [];
      const occurrences = publicationsIn(value, operation.id, path);
      if (occurrences === 0) continue;
      publications += occurrences;
      found = { operationId: candidate.id, path };
    }
    if (publications !== 1 || found === undefined) continue;
    derived[index] = { ...operation, owner: found };
  }
  return derived;
};

type ValuePath = ({ readonly key: string } | { readonly index: string })[];

/**
 * The value an operation publishes, for the operations that may own a container.
 *
 * The set `validate.ts` allows as owners, and no wider: a set retraction or a text mark carries a
 * value but cannot own what it names. `wire.rs` admits exactly these too, or the two decoders can
 * disagree about which operation owns a container in one frame.
 */
const OWNING_OPERATIONS = new Set([
  "registerAssign",
  "setAdd",
  "mapAssign",
  "sequenceInsert",
  "treeInsert",
]);

const publishedValue = (operation: Operation): CrdtScalar | undefined =>
  OWNING_OPERATIONS.has(operation.type) && "value" in operation
    ? (operation.value as CrdtScalar)
    : undefined;

/**
 * How many times `value` names `container`, recording the path to the first occurrence.
 *
 * Counted rather than short-circuited: two references inside one array would otherwise look like
 * one publication and take an owner the law refuses.
 */
const publicationsIn = (value: CrdtScalar, container: string, path: ValuePath): number => {
  if (value.type === "container") return value.containerId === container ? 1 : 0;
  if (value.type === "array") {
    return value.items.reduce((total, item, index) => {
      const here: ValuePath = [{ index: String(index) }];
      const found = publicationsIn(item, container, here);
      if (found > 0 && path.length === 0) path.push(...here);
      return total + found;
    }, 0);
  }
  if (value.type === "object") {
    return value.entries.reduce((total, entry) => {
      const here: ValuePath = [{ key: entry.key }];
      const found = publicationsIn(entry.value, container, here);
      if (found > 0 && path.length === 0) path.push(...here);
      return total + found;
    }, 0);
  }
  return 0;
};

const operationOf = (authored: AuthoredOperation, id: string): Operation => {
  switch (authored.type) {
    case "containerCreate":
      return {
        type: "containerCreate",
        id,
        kind: CONTAINER_KINDS[authored.kind] as ContainerKind,
        owner: { operationId: id, path: [] },
      };
    case "groupVisibilityAssign":
      return {
        type: "groupVisibilityAssign",
        id,
        groupId: groupText(authored.groupId),
        visible: authored.visible,
      };
    case "registerAssign":
    case "setAdd":
    case "setRetract":
      return {
        type: authored.type,
        id,
        containerId: address(authored.address),
        value: scalarOf(authored.value),
      };
    case "countAdd":
      return {
        type: "countAdd",
        id,
        containerId: address(authored.address),
        delta: authored.delta.toString(10),
      };
    case "mapAssign":
      return {
        type: "mapAssign",
        id,
        containerId: address(authored.address),
        key: text(authored.key),
        value: scalarOf(authored.value),
      };
    case "mapRetract":
      return {
        type: "mapRetract",
        id,
        containerId: address(authored.address),
        key: text(authored.key),
      };
    case "sequenceInsert":
      return {
        type: "sequenceInsert",
        id,
        containerId: address(authored.address),
        elementId: id,
        afterPositionId: optionalOperation(authored.after),
        value: scalarOf(authored.value),
      };
    case "sequenceMove":
      return {
        type: "sequenceMove",
        id,
        containerId: address(authored.address),
        elementId: operationText(authored.elementId),
        afterPositionId: optionalOperation(authored.after),
      };
    case "sequenceRetract":
      return {
        type: "sequenceRetract",
        id,
        containerId: address(authored.address),
        elementId: operationText(authored.elementId),
      };
    case "textInsert":
      return {
        type: "textInsert",
        id,
        containerId: address(authored.address),
        afterScalarId: authored.after === null ? null : scalarText(authored.after),
        text: text(authored.text),
      };
    case "textRetract":
      return {
        type: "textRetract",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(scalarText),
      };
    case "textMarkAssign":
      return {
        type: "textMarkAssign",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(scalarText),
        key: text(authored.key),
        value: scalarOf(authored.value),
        affinity: affinityOf(authored.affinity),
      };
    case "textMarkRetract":
      return {
        type: "textMarkRetract",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(scalarText),
        key: text(authored.key),
        affinity: affinityOf(authored.affinity),
      };
    case "treeInsert":
      return {
        type: "treeInsert",
        id,
        containerId: address(authored.address),
        nodeId: id,
        parentNodeId: optionalOperation(authored.parent),
        afterPositionId: optionalOperation(authored.after),
        value: scalarOf(authored.value),
      };
    case "treeMove":
      return {
        type: "treeMove",
        id,
        containerId: address(authored.address),
        nodeId: operationText(authored.nodeId),
        parentNodeId: optionalOperation(authored.parent),
        afterPositionId: optionalOperation(authored.after),
      };
    case "treeRetract":
      return {
        type: "treeRetract",
        id,
        containerId: address(authored.address),
        nodeId: operationText(authored.nodeId),
      };
  }
};

export type DecodedFrame = {
  readonly group: Group;
  readonly operations: readonly AuthoredOperation[];
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly contextRootHex: string;
};

/**
 * Decode one complete frame.
 *
 * The frame owns its whole length: the prelude's declared size is compared against the bytes
 * actually received, which is the one field that catches a frame reassembled from the wrong pieces.
 * Everything past that point is the decoder's own canonicality — a minimal varint, one spelling of
 * zero, ordered object keys, ascending scalar identities — so a frame that decodes at all is the
 * only frame that could have carried these operations.
 *
 * The wire commits to a causal-context root rather than to a dependency array, so a decoded group
 * carries no dependency labels. Its causal placement travels in `contextRootHex` instead — the
 * digest of the clock over what its author had applied — which `component/crdt/context.ts` resolves
 * against the groups this field holds.
 */
export const decodeFrame = (frame: Uint8Array): DecodedFrame => {
  const prelude = decodeGroupPrelude(frame, frame.length);
  if (prelude.status === "rejected") {
    throw new Error(`CRDT group is not canonical: ${prelude.code}`);
  }
  const operations = decodeGroupOperations(frame, prelude.operationCount);
  const groupId = frame.subarray(9, 9 + GROUP_ID_BYTES);
  const id = groupText(groupId);
  return {
    group: {
      id,
      actorId: hex(groupId.subarray(0, ACTOR_BYTES)),
      counter: u64(groupId.subarray(ACTOR_BYTES)).toString(10),
      epoch: prelude.epoch,
      dependencyGroupIds: [],
      operations: withDerivedOwners(
        operations.map((authored, ordinal) => operationOf(authored, `${id}:${ordinal}`)),
      ),
    },
    operations,
    actor: groupId.slice(0, ACTOR_BYTES),
    counter: u64(groupId.subarray(ACTOR_BYTES)),
    contextRootHex: prelude.authorContextRootHex,
  };
};
