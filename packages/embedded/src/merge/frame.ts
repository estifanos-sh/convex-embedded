import { u16be, u32be, u64be } from "./bytes.js";
import { Context, type ContextLeaf } from "./context.js";
import { concat, hex, unhex } from "./identity.js";
import type { ContainerKind, Group, MergeScalar, Operation, OwnerPath } from "./model.js";
import { Authored, CONTAINER_KINDS, type AuthoredOperation } from "./operation.js";
import { GROUP_PRELUDE_BYTES, Prelude } from "./prelude.js";
import { ByteReader } from "./reader.js";
import { refuse } from "./refusal.js";
import type { MergeValue } from "./value.js";
import { base64 } from "../lib/base64";

/** Identity spellings must match `crates/merge/src/wire.rs` so hosted and device merges agree. */

const ACTOR_BYTES = 16;
const GROUP_ID_BYTES = 24;
const OPERATION_ID_BYTES = 25;
const SCALAR_ID_BYTES = 27;
const GROUP_ID_AT = 4;
const EPOCH_AT = 28;
const ROOT_AT = 36;

/** The address the readable model gives a field's one reserved root container. */
export const ROOT = "";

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

/**
 * The twenty-seven bytes of one text scalar and its `actor:counter:ordinal/offset` spelling.
 *
 * A materialized read reports a scalar by that name, and an author that means "after this scalar"
 * has to put the identity back on the wire.
 */
export const ScalarText = {
  encode(bytes: Uint8Array): string {
    const offset = new DataView(bytes.buffer, bytes.byteOffset).getUint16(OPERATION_ID_BYTES);
    return `${operationText(bytes.subarray(0, OPERATION_ID_BYTES))}/${offset}`;
  },
  decode(text: string): Uint8Array | undefined {
    const slash = text.lastIndexOf("/");
    if (slash < 0) return undefined;
    const [actor, counterText, ordinalText, ...more] = text.slice(0, slash).split(":");
    if (actor === undefined || more.length > 0 || !/^[0-9a-f]{32}$/.test(actor)) return undefined;
    const counter = Number(counterText);
    const ordinal = Number(ordinalText);
    const offset = Number(text.slice(slash + 1));
    if (!Number.isSafeInteger(counter) || !Number.isInteger(ordinal) || !Number.isInteger(offset)) {
      return undefined;
    }
    const out = new Uint8Array(SCALAR_ID_BYTES);
    out.set(unhex(actor));
    new DataView(out.buffer).setBigUint64(ACTOR_BYTES, BigInt(counter), false);
    out[OPERATION_ID_BYTES - 1] = ordinal & 0xff;
    out[OPERATION_ID_BYTES] = (offset >> 8) & 0xff;
    out[OPERATION_ID_BYTES + 1] = offset & 0xff;
    return out;
  },
};

const address = (container: Uint8Array | null): string =>
  container === null ? ROOT : operationText(container);

const optionalOperation = (id: Uint8Array | null): string | null =>
  id === null ? null : operationText(id);

/**
 * One decoded value as the merge engine's scalar.
 *
 * A float keeps its raw bits alongside the number it denotes, because equality in a set is by bytes
 * and `+0` and `-0` are one number but two values. A container reference carries no kind on the
 * wire; `withDerivedContainers` resolves it after the complete group has been decoded.
 */
const scalar = (value: MergeValue): MergeScalar => {
  switch (value.kind) {
    case "null":
      return { type: "null" };
    case "boolean":
      return { type: "boolean", value: value.value };
    case "string":
      return { type: "string", value: value.value };
    case "bigint":
      return { type: "integer", value: value.value.toString(10) };
    case "number":
      return { type: "float", bits: value.bits.toString(16).padStart(16, "0") };
    case "bytes":
      return { type: "bytes", base64: base64(value.value) };
    case "container":
      return { type: "container", containerId: operationText(value.operationId), kind: "text" };
    case "array":
      return { type: "array", items: value.items.map(scalar) };
    case "object":
      return {
        type: "object",
        entries: value.entries.map((entry) => ({ key: entry.key, value: scalar(entry.value) })),
      };
  }
};

const utf8 = new TextDecoder("utf-8", { fatal: true });

const text = (bytes: Uint8Array): string => utf8.decode(bytes);

const affinity = (bits: number) => ({
  start: (bits & 0b10) === 0 ? "fixed" : "expand",
  end: (bits & 0b01) === 0 ? "fixed" : "expand",
});

/**
 * Point each `container.create` at the operation that publishes its ref, and at where inside that
 * operation's value it sits.
 *
 * the rule: a create "accepts no owner path: the engine derives the owner operation
 * and canonical path from exactly one publication of that ref in the same group". The frame carries
 * only the kind, so the owner has to be recovered here. Left naming itself, a create can never
 * activate — activation asks whether the owner is a materialized winner among some container's
 * operations, and a create belongs to no container, so every dynamic container stays inert.
 *
 * Zero or several publications leave the create naming itself. The law rejects the whole group for
 * that; refusing here would reject frames this decoder has always accepted, and the container stays
 * inactive either way. The mirror of `derive_container_owners` in `crates/merge/src/wire.rs`
 * — the two decoders have to agree, or a client and the component read one frame differently.
 */
const withKind = (value: MergeScalar, creates: ReadonlyMap<string, ContainerKind>): MergeScalar => {
  if (value.type === "container") {
    const kind = creates.get(value.containerId);
    return kind === undefined ? value : { ...value, kind };
  }
  if (value.type === "array") {
    return { ...value, items: value.items.map((item) => withKind(item, creates)) };
  }
  if (value.type === "object") {
    return {
      ...value,
      entries: value.entries.map((entry) => ({
        ...entry,
        value: withKind(entry.value, creates),
      })),
    };
  }
  return value;
};

const withDerivedContainers = (operations: readonly Operation[]): Operation[] => {
  const creates = new Map<string, ContainerKind>();
  for (const operation of operations) {
    if (operation.type === "containerCreate") creates.set(operation.id, operation.kind);
  }
  const derived = operations.map((operation) =>
    "value" in operation ? { ...operation, value: withKind(operation.value, creates) } : operation,
  );
  for (const [index, operation] of derived.entries()) {
    if (operation.type !== "containerCreate") continue;
    let found: { operationId: string; path: OwnerPath } | undefined;
    let publications = 0;
    for (const candidate of derived) {
      const value = publishedValue(candidate);
      if (value === undefined) continue;
      const path: OwnerPath[number][] = [];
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

/**
 * The value an operation publishes, for the operations that may own a container.
 *
 * The set `validate.ts` allows as owners, and no wider: a set retraction or a text mark carries a
 * value but cannot own what it names. `wire.rs` admits exactly these too, or the two decoders can
 * disagree about which operation owns a container in one frame.
 */
const publishedValue = (operation: Operation): MergeScalar | undefined => {
  switch (operation.type) {
    case "registerAssign":
    case "setAdd":
    case "mapAssign":
    case "sequenceInsert":
    case "treeInsert":
      return operation.value;
    default:
      return undefined;
  }
};

/**
 * How many times `value` names `container`, recording the path to the first occurrence.
 *
 * Counted rather than short-circuited: two references inside one array would otherwise look like
 * one publication and take an owner the law refuses.
 */
const publicationsIn = (
  value: MergeScalar,
  container: string,
  path: OwnerPath[number][],
): number => {
  if (value.type === "container") return value.containerId === container ? 1 : 0;
  if (value.type === "array") {
    return value.items.reduce((total, item, index) => {
      const here: OwnerPath[number][] = [{ index: String(index) }];
      const found = publicationsIn(item, container, here);
      if (found > 0 && path.length === 0) path.push(...here);
      return total + found;
    }, 0);
  }
  if (value.type === "object") {
    return value.entries.reduce((total, entry) => {
      const here: OwnerPath[number][] = [{ key: entry.key }];
      const found = publicationsIn(entry.value, container, here);
      if (found > 0 && path.length === 0) path.push(...here);
      return total + found;
    }, 0);
  }
  return 0;
};

/**
 * One authored operation as the readable model's operation.
 *
 * The identity is assigned from the group and the ordinal rather than read from the payload: an
 * operation's name is where it sits in the group that carried it, and a payload-chosen one could
 * claim an ordinal another operation already spent.
 */
const readable = (authored: AuthoredOperation, id: string): Operation => {
  switch (authored.type) {
    case "containerCreate": {
      const kind = CONTAINER_KINDS[authored.kind];
      if (kind === undefined) throw new Error(`unknown container kind ${authored.kind}`);
      return { type: "containerCreate", id, kind, owner: { operationId: id, path: [] } };
    }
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
        value: scalar(authored.value),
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
        value: scalar(authored.value),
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
        value: scalar(authored.value),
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
        afterScalarId: authored.after === null ? null : ScalarText.encode(authored.after),
        text: text(authored.text),
      };
    case "textRetract":
      return {
        type: "textRetract",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(ScalarText.encode),
      };
    case "textMarkAssign":
      return {
        type: "textMarkAssign",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(ScalarText.encode),
        key: text(authored.key),
        value: scalar(authored.value),
        affinity: affinity(authored.affinity),
      };
    case "textMarkRetract":
      return {
        type: "textMarkRetract",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(ScalarText.encode),
        key: text(authored.key),
        affinity: affinity(authored.affinity),
      };
    case "treeInsert":
      return {
        type: "treeInsert",
        id,
        containerId: address(authored.address),
        nodeId: id,
        parentNodeId: optionalOperation(authored.parent),
        afterPositionId: optionalOperation(authored.after),
        value: scalar(authored.value),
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

export type GroupHeader = {
  readonly groupId: Uint8Array;
  readonly epoch: bigint;
  readonly authorContextRoot: Uint8Array;
  /**
   * The leaves the root digests, sorted by actor; empty for the empty clock. They follow the
   * operations on the wire so the 70-byte prelude and every zero-leaf frame keep their spelling.
   */
  readonly authorContext?: readonly ContextLeaf[];
};

/**
 * One complete group frame: its bytes and what they say.
 *
 * Authored from a header and operations, the bytes are derived; decoded, the bytes are the source
 * and the parts are read from them. Either way the frame owns its whole length: the prelude's
 * declared size is compared against the bytes actually received, which is the one field that
 * catches a frame reassembled from the wrong pieces. Everything past that point is the decoder's
 * own canonicality — a minimal varint, one spelling of zero, ordered object keys, ascending scalar
 * identities — so a frame that decodes at all is the only frame that could have carried these
 * operations.
 *
 * The wire commits to a causal-context root rather than to a dependency array, so a decoded group
 * carries no dependency labels. Its causal placement travels in `root` instead — the digest of the
 * clock over what its author had applied — which `Clock` resolves against the groups a field holds.
 */
export class Frame {
  readonly bytes: Uint8Array;
  readonly groupId: Uint8Array;
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly epoch: bigint;
  /** The context root digest, as the prelude carries it. */
  readonly root: string;
  readonly context: Context;
  readonly operations: readonly AuthoredOperation[];
  readonly group: Group;

  /** `bytes`, when given, are the canonical encoding of exactly this header and these operations. */
  constructor(header: GroupHeader, operations: readonly AuthoredOperation[], bytes?: Uint8Array) {
    if (operations.length === 0 || operations.length > 256) refuse("limitExceeded");
    this.context = new Context(header.authorContext ?? []);
    this.bytes = bytes ?? Frame.#encode(header, this.context, operations);
    this.groupId = header.groupId;
    this.actor = header.groupId.slice(0, ACTOR_BYTES);
    this.counter = u64(header.groupId.subarray(ACTOR_BYTES));
    this.epoch = header.epoch;
    this.root = hex(header.authorContextRoot);
    this.operations = operations;
    const id = groupText(header.groupId);
    this.group = {
      id,
      actorId: hex(this.actor),
      counter: this.counter.toString(10),
      epoch: header.epoch.toString(10),
      dependencyGroupIds: [],
      operations: withDerivedContainers(
        operations.map((authored, ordinal) => readable(authored, `${id}:${ordinal}`)),
      ),
    };
  }

  static decode(bytes: Uint8Array): Frame {
    const prelude = Prelude.decode(bytes, bytes.length);
    if (prelude.status === "rejected") {
      throw new Error(`merge group is not canonical: ${prelude.code}`);
    }
    const body = bytes.subarray(GROUP_PRELUDE_BYTES);
    if (prelude.operationCount > body.length) refuse("truncated");
    const reader = new ByteReader(body);
    const operations: AuthoredOperation[] = [];
    for (let ordinal = 0; ordinal < prelude.operationCount; ordinal += 1) {
      operations.push(Authored.decode(reader));
    }
    const context = Context.decode(reader.rest);
    return new Frame(
      {
        groupId: bytes.subarray(GROUP_ID_AT, GROUP_ID_AT + GROUP_ID_BYTES),
        epoch: BigInt(prelude.epoch),
        authorContextRoot: bytes.subarray(ROOT_AT, ROOT_AT + 32),
        authorContext: context.leaves,
      },
      operations,
      bytes,
    );
  }

  /** The declared length is derived from finished bytes; the decoder checks it against the frame. */
  static #encode(
    header: GroupHeader,
    context: Context,
    operations: readonly AuthoredOperation[],
  ): Uint8Array {
    const body = concat(...operations.map(Authored.encode));
    const leaves = context.encode();
    const declared = GROUP_PRELUDE_BYTES + body.length + leaves.length;
    return concat(
      u32be(declared),
      header.groupId,
      u64be(header.epoch),
      header.authorContextRoot,
      u16be(operations.length),
      body,
      leaves,
    );
  }

  /**
   * The same frame in another epoch; the pair of `crates/merge/src/rekey.rs`.
   *
   * A restore starts a new field generation on the history a revision kept. Every identity in that
   * history is epoch-independent, so the frame travels as it is; only the epoch the prelude names
   * and the context root digested over that epoch change. The deployment and every replica rewrite
   * the same bytes the same way, so the restored checkpoint hashes the same everywhere.
   */
  rekey(epoch: bigint): Frame {
    const root = unhex(this.context.root(epoch));
    const out = new Uint8Array(new ArrayBuffer(this.bytes.length));
    out.set(this.bytes);
    new DataView(out.buffer).setBigUint64(EPOCH_AT, epoch, false);
    out.set(root, ROOT_AT);
    return new Frame(
      {
        groupId: this.groupId,
        epoch,
        authorContextRoot: root,
        authorContext: this.context.leaves,
      },
      this.operations,
      out,
    );
  }
}
