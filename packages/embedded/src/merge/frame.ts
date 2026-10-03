import { ByteReader, u16be, u32be, u64be } from "./bytes.js";
import { Clock, type ContextLeaf, Witness } from "./clock.js";
import { concat, hex, unhex } from "./identity.js";
import type { ContainerKind, Group, MergeScalar, Operation, OwnerPath } from "./model.js";
import {
  CONTAINER_KINDS,
  type AuthoredOperation,
  decodeAuthored,
  encodeAuthored,
} from "./operation.js";
import { refuse } from "./refusal.js";
import {
  REQUIREMENT_TAG,
  type Requirement,
  decodeRequirement,
  encodeRequirement,
  requirementTarget,
} from "./requirement.js";
import type { MergeValue } from "./value.js";
import { base64 } from "../lib/base64";
import { EmbeddedInvariantError } from "../lib/error";

/** Identity spellings must match `crates/merge/src/wire.rs` so hosted and device merges agree. */

const ACTOR_BYTES = 16;
const GROUP_ID_BYTES = 24;
const OPERATION_ID_BYTES = 25;
const SCALAR_ID_BYTES = 27;
/** declaredBytes 4 || groupId 24 || epoch 8 || contextRoot 32 || fieldLineage 32 || count 2 */
export const GROUP_PRELUDE_BYTES = 102;
const GROUP_ID_AT = 4;
const EPOCH_AT = GROUP_ID_AT + GROUP_ID_BYTES;
const ROOT_AT = EPOCH_AT + 8;
const LINEAGE_AT = ROOT_AT + 32;
const COUNT_AT = LINEAGE_AT + 32;
/** The lineage key of an unscoped field, which no field derives. */
export const UNSCOPED_LINEAGE: Uint8Array = new Uint8Array(32);
/** An operation ordinal is a `u8`, so a group carries 1..256 of them. */
const MAX_OPERATIONS = 256;

/** The address the readable model gives a field's one reserved root container. */
export const ROOT = "";

/**
 * The group prelude: the first 102 bytes of an authored group.
 *
 * Reading it is how a group is classified before its body is allocated, which is why
 * `declaredBytes` keeps its whole structural `u32` domain here. The 262,144-byte ceiling is
 * admission's, not this decoder's — a group declaring more is structurally valid and refused later,
 * outer-only, before identity publication (the rule).
 */

export type PreludeRejection =
  | "truncated"
  | "declaredLengthMismatch"
  | "zeroActor"
  | "emptyGroup"
  | "limitExceeded";

export type Prelude = {
  readonly declaredBytes: number;
  readonly groupIdHex: string;
  readonly epoch: string;
  readonly authorContextRootHex: string;
  readonly fieldLineageHex: string;
  readonly operationCount: number;
};

export type PreludeResult =
  | ({ readonly status: "valid" } & Prelude)
  | { readonly status: "rejected"; readonly code: PreludeRejection };

const rejected = (code: PreludeRejection): PreludeResult => ({ status: "rejected", code });

/** The parts a prelude is written from; `declaredBytes` is the length of the whole frame. */
export type PreludeParts = {
  readonly declaredBytes: number;
  readonly groupId: Uint8Array;
  readonly epoch: bigint;
  readonly authorContextRoot: Uint8Array;
  readonly fieldLineage: Uint8Array;
  readonly operationCount: number;
};

/** The prelude's bytes, in wire order; the one place this language writes its layout. */
export function encodePrelude(parts: PreludeParts): Uint8Array {
  return concat(
    u32be(parts.declaredBytes),
    parts.groupId,
    u64be(parts.epoch),
    parts.authorContextRoot,
    parts.fieldLineage,
    u16be(parts.operationCount),
  );
}

/**
 * The order of the checks is itself the contract, not an implementation detail: the corpus pins
 * a zero actor ahead of both a truncated epoch and a declared-length mismatch, and that mismatch
 * ahead of an out-of-range operation count. Reordering them reports a different fault for the
 * same bytes.
 *
 * `enclosingFrameBytes` is what the carrier says this group occupies. It is compared rather than
 * trusted, so a group cannot declare one length and be framed at another.
 */
export function decodePrelude(bytes: Uint8Array, enclosingFrameBytes: number): PreludeResult {
  if (bytes.length < EPOCH_AT) return rejected("truncated");

  // The actor is judged as soon as its bytes are complete, ahead of the rest of the prelude: the
  // corpus puts a zero actor before both a truncated epoch and a declared-length mismatch.
  const groupId = bytes.subarray(GROUP_ID_AT, EPOCH_AT);
  if (groupId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) return rejected("zeroActor");

  if (bytes.length < GROUP_PRELUDE_BYTES) return rejected("truncated");

  // Length is judged only once the whole prelude is present, so incomplete bytes are reported as
  // the truncation they are rather than as a length the sender never finished stating.
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const declaredBytes = view.getUint32(0);
  if (declaredBytes < GROUP_PRELUDE_BYTES || declaredBytes !== enclosingFrameBytes) {
    return rejected("declaredLengthMismatch");
  }

  const operationCount = view.getUint16(COUNT_AT);
  if (operationCount === 0) return rejected("emptyGroup");
  if (operationCount > MAX_OPERATIONS) return rejected("limitExceeded");

  return {
    status: "valid",
    declaredBytes,
    groupIdHex: hex(groupId),
    epoch: view.getBigUint64(EPOCH_AT).toString(10),
    authorContextRootHex: hex(bytes.subarray(ROOT_AT, LINEAGE_AT)),
    fieldLineageHex: hex(bytes.subarray(LINEAGE_AT, COUNT_AT)),
    operationCount,
  };
}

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
export function encodeScalarText(bytes: Uint8Array): string {
  const offset = new DataView(bytes.buffer, bytes.byteOffset).getUint16(OPERATION_ID_BYTES);
  return `${operationText(bytes.subarray(0, OPERATION_ID_BYTES))}/${offset}`;
}

export function decodeScalarText(text: string): Uint8Array | undefined {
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
}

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
export const scalar = (value: MergeValue): MergeScalar => {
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
  if (creates.size === 0) return derived;
  const published = new Map<string, Publication>();
  for (const candidate of derived) {
    const value = publishedValue(candidate);
    if (value !== undefined) publications(value, candidate.id, undefined, published);
  }
  for (const [index, operation] of derived.entries()) {
    if (operation.type !== "containerCreate") continue;
    const publication = published.get(operation.id);
    if (publication === undefined || publication.count !== 1) continue;
    derived[index] = { ...operation, owner: publication.owner };
  }
  return derived;
};

/** Where a container is published in one group, and how many times. */
type Publication = { count: number; readonly owner: { operationId: string; path: OwnerPath } };

/**
 * The value an operation publishes, for the operations that may own a container.
 *
 * The set `validate.ts` allows as owners, and no wider: a set retraction or a text mark carries a
 * value but cannot own what it names. `wire.rs` admits exactly these too, or the two decoders can
 * disagree about which operation owns a container in one frame.
 */
const publishedValue = (operation: Operation): MergeScalar | undefined => {
  switch (operation.type) {
    case "cellAssign":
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
 * Records every container `value` names into `published`, in one walk of the group's values.
 *
 * Each reference counts, so two inside one array are two publications and take no owner. An
 * owner's path is the step from the published value to the item or entry holding the reference,
 * one segment deep, as `publications_in` in `wire.rs` records it.
 */
const publications = (
  value: MergeScalar,
  operationId: string,
  step: OwnerPath[number] | undefined,
  published: Map<string, Publication>,
): void => {
  if (value.type === "container") {
    const held = published.get(value.containerId);
    if (held !== undefined) held.count += 1;
    else {
      const path = step === undefined ? [] : [step];
      published.set(value.containerId, { count: 1, owner: { operationId, path } });
    }
  } else if (value.type === "array") {
    for (const [index, item] of value.items.entries()) {
      publications(item, operationId, step ?? { index: String(index) }, published);
    }
  } else if (value.type === "object") {
    for (const entry of value.entries) {
      publications(entry.value, operationId, step ?? { key: entry.key }, published);
    }
  }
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
      if (kind === undefined)
        throw new EmbeddedInvariantError(`unknown container kind ${authored.kind}`);
      return { type: "containerCreate", id, kind, owner: { operationId: id, path: [] } };
    }
    case "groupVisibilityAssign":
      return {
        type: "groupVisibilityAssign",
        id,
        groupId: groupText(authored.groupId),
        visible: authored.visible,
      };
    case "cellAssign":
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
        afterScalarId: authored.after === null ? null : encodeScalarText(authored.after),
        text: text(authored.text),
      };
    case "textRetract":
      return {
        type: "textRetract",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(encodeScalarText),
      };
    case "textMarkAssign":
      return {
        type: "textMarkAssign",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(encodeScalarText),
        key: text(authored.key),
        value: scalar(authored.value),
        affinity: affinity(authored.affinity),
      };
    case "textMarkRetract":
      return {
        type: "textMarkRetract",
        id,
        containerId: address(authored.address),
        scalarIds: authored.scalarIds.map(encodeScalarText),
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
  /** The canonical lineage key of the field the group is authored for; unscoped when absent. */
  readonly lineage?: Uint8Array;
  /** How a receiver rebuilds the context the root commits to; trails the operations on the wire. */
  readonly witness?: Witness;
  /**
   * The whole context the root digests, for an author that states it rather than a witness: it
   * travels as the self-contained witness of those leaves.
   */
  readonly authorContext?: readonly ContextLeaf[];
  /** What admission must confirm before the group lands; on the wire they trail the operations. */
  readonly requirements?: readonly Requirement[];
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
  /** The canonical lineage key of the field the group was authored for. */
  readonly lineage: Uint8Array;
  readonly witness: Witness;
  readonly operations: readonly AuthoredOperation[];
  readonly requirements: readonly Requirement[];
  readonly group: Group;

  /** `bytes`, when given, are the canonical encoding of exactly this header and these operations. */
  constructor(header: GroupHeader, operations: readonly AuthoredOperation[], bytes?: Uint8Array) {
    const requirements = header.requirements ?? [];
    if (operations.length === 0 || operations.length + requirements.length > MAX_OPERATIONS) {
      refuse("limitExceeded");
    }
    const targets = new Set(requirements.map((each) => requirementTarget(each)));
    if (targets.size !== requirements.length) refuse("nonCanonical");
    this.witness =
      header.witness ??
      (header.authorContext === undefined ? Witness.EMPTY : Witness.full(header.authorContext));
    this.requirements = requirements;
    this.bytes = bytes ?? Frame.#encode(header, this.witness, operations, requirements);
    this.groupId = header.groupId;
    this.actor = header.groupId.slice(0, ACTOR_BYTES);
    this.counter = u64(header.groupId.subarray(ACTOR_BYTES));
    this.epoch = header.epoch;
    this.root = hex(header.authorContextRoot);
    this.lineage = header.lineage ?? UNSCOPED_LINEAGE;
    this.operations = operations;
    const id = groupText(header.groupId);
    this.group = {
      id,
      actorId: hex(this.actor),
      counter: this.counter.toString(10),
      epoch: header.epoch.toString(10),
      dependencyGroupIds: [],
      operations: Frame.readable(
        id,
        operations.map((authored, ordinal) => [ordinal, authored] as const),
      ),
    };
  }

  /**
   * Group `id`'s operations as the fold reads them, each at the ordinal it was authored at, with
   * every create's owner and every reference's kind derived among the operations given.
   */
  static readable(
    this: void,
    id: string,
    operations: readonly (readonly [number, AuthoredOperation])[],
  ): Operation[] {
    return withDerivedContainers(
      operations.map(([ordinal, authored]) => readable(authored, `${id}:${ordinal}`)),
    );
  }

  static decode(bytes: Uint8Array): Frame {
    const prelude = decodePrelude(bytes, bytes.length);
    if (prelude.status === "rejected") {
      refuse(prelude.code);
    }
    const body = bytes.subarray(GROUP_PRELUDE_BYTES);
    if (prelude.operationCount > body.length) refuse("truncated");
    const reader = new ByteReader(body);
    const operations: AuthoredOperation[] = [];
    const requirements: Requirement[] = [];
    const targets = new Set<string>();
    for (let ordinal = 0; ordinal < prelude.operationCount; ordinal += 1) {
      if (reader.rest[0] === REQUIREMENT_TAG) {
        if (operations.length === 0) refuse("nonCanonical");
        reader.byte();
        const requirement = decodeRequirement(reader);
        const target = requirementTarget(requirement);
        if (targets.has(target)) refuse("nonCanonical");
        targets.add(target);
        requirements.push(requirement);
      } else if (requirements.length > 0) {
        refuse("nonCanonical");
      } else {
        operations.push(decodeAuthored(reader));
      }
    }
    const witness = Witness.decode(reader.rest);
    return new Frame(
      {
        groupId: bytes.subarray(GROUP_ID_AT, GROUP_ID_AT + GROUP_ID_BYTES),
        epoch: BigInt(prelude.epoch),
        authorContextRoot: bytes.subarray(ROOT_AT, ROOT_AT + 32),
        lineage: bytes.subarray(LINEAGE_AT, LINEAGE_AT + 32),
        witness,
        requirements,
      },
      operations,
      bytes,
    );
  }

  /** The declared length is derived from finished bytes; the decoder checks it against the frame. */
  static #encode(
    header: GroupHeader,
    witness: Witness,
    operations: readonly AuthoredOperation[],
    requirements: readonly Requirement[],
  ): Uint8Array {
    const body = concat(
      ...operations.map(encodeAuthored),
      ...requirements.map((each) => encodeRequirement(each)),
    );
    const leaves = witness.encode();
    return concat(
      encodePrelude({
        declaredBytes: GROUP_PRELUDE_BYTES + body.length + leaves.length,
        groupId: header.groupId,
        epoch: header.epoch,
        authorContextRoot: header.authorContextRoot,
        fieldLineage: header.lineage ?? UNSCOPED_LINEAGE,
        operationCount: operations.length + requirements.length,
      }),
      body,
      leaves,
    );
  }

  /**
   * The bytes this group's identity is: the prelude past its declared length, and the operations.
   * The witness that follows is how one receiver rebuilds the context the root commits to; two
   * frames of one group may describe it against different bases and are still one group.
   */
  get identity(): Uint8Array {
    return this.bytes.subarray(4, this.bytes.length - this.witness.encode().length);
  }

  /** The same frame with its epoch and context root replaced, its witness kept. */
  #carried(epoch: bigint, root: Uint8Array): Frame {
    const out = new Uint8Array(new ArrayBuffer(this.bytes.length));
    out.set(this.bytes);
    new DataView(out.buffer).setBigUint64(EPOCH_AT, epoch, false);
    out.set(root, ROOT_AT);
    return new Frame(
      {
        groupId: this.groupId,
        epoch,
        authorContextRoot: root,
        lineage: this.lineage,
        witness: this.witness,
        requirements: this.requirements,
      },
      this.operations,
      out,
    );
  }

  /**
   * `frames` of one field and epoch, in the order they were placed, carried into `epoch`; the pair
   * of `crates/merge/src/checkpoint.rs` `rekey`. A restore starts a new field generation on the
   * history a revision kept. Every identity in it is epoch-independent, so each frame travels as
   * it is; only the epoch the prelude names and the root digested over that epoch change. Each
   * frame's context is rebuilt from its witness against the frames before it and must resolve to
   * the root it carries, so a root its witness does not reproduce is refused, not laundered.
   */
  static rekey(frames: readonly Frame[], epoch: bigint): Frame[] {
    const [first] = frames;
    if (first === undefined) return [];
    if (frames.some((frame) => frame.epoch !== first.epoch)) refuse("foreignEpoch");
    const clock = new Clock(first.epoch, first.lineage);
    return frames.map((frame) => {
      // A witness naming a group the history does not carry before it is not a consistent cut.
      if (clock.missing(frame.witness)) return refuse("unknownDependency");
      const resolved = clock.advance(frame.group, frame.root, frame.witness);
      if (resolved === undefined) return refuse("contextMismatch");
      if ("refused" in resolved) return refuse(resolved.refused);
      return frame.#carried(epoch, unhex(resolved.context.root(epoch, frame.lineage)));
    });
  }
}

const length = (bytes: Uint8Array, at: number): number =>
  new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(at, false);

/**
 * A checkpoint is exactly the frames it folds, each behind its own `u32` length, rather than a
 * second encoding that could disagree with them.
 */
export class Checkpoint {
  readonly frames: readonly Frame[];

  constructor(frames: readonly Frame[]) {
    this.frames = frames;
  }

  static decode(bytes: Uint8Array): Checkpoint {
    const frames: Frame[] = [];
    let at = 0;
    while (at < bytes.length) {
      if (at + 4 > bytes.length) refuse("truncated");
      const size = length(bytes, at);
      at += 4;
      if (at + size > bytes.length) refuse("truncated");
      frames.push(Frame.decode(bytes.subarray(at, at + size)));
      at += size;
    }
    return new Checkpoint(frames);
  }

  encode(): Uint8Array<ArrayBuffer> {
    const total = this.frames.reduce((sum, frame) => sum + frame.bytes.length + 4, 0);
    const out = new Uint8Array(new ArrayBuffer(total));
    const view = new DataView(out.buffer);
    let at = 0;
    for (const { bytes } of this.frames) {
      view.setUint32(at, bytes.length, false);
      out.set(bytes, at + 4);
      at += bytes.length + 4;
    }
    return out;
  }

  /** A checkpoint is one field generation's history; frames of two generations rekey as none. */
  rekey(epoch: bigint): Checkpoint {
    return new Checkpoint(Frame.rekey(this.frames, epoch));
  }
}

/**
 * One update: a lone group frame, or a checkpoint of them.
 *
 * The component feeds both through one door — a push carries one authored group, or, when a
 * re-offer carries everything durable state is missing, a container of them. Two groups cannot
 * become one without changing their identities, so the alternative to accepting a container is
 * losing one of them.
 */
export class Update {
  readonly bytes: Uint8Array;
  readonly #update: Frame | Checkpoint;

  private constructor(bytes: Uint8Array, update: Frame | Checkpoint) {
    this.bytes = bytes;
    this.#update = update;
  }

  /**
   * A frame's first four bytes are its own length; a checkpoint's are its first frame's, four less
   * than the whole. That prefix alone picks the grammar, so a malformed frame is refused as a frame.
   * An update carries at least one frame, so empty bytes are `truncated` before the first.
   */
  static decode(bytes: Uint8Array): Update {
    if (bytes.length === 0) refuse("truncated");
    return new Update(
      bytes,
      bytes.length >= 4 && length(bytes, 0) === bytes.length
        ? Frame.decode(bytes)
        : Checkpoint.decode(bytes),
    );
  }

  get frames(): readonly Frame[] {
    return this.#update instanceof Frame ? [this.#update] : this.#update.frames;
  }

  /** The same update in another epoch, framed as it arrived. */
  rekey(epoch: bigint): Uint8Array<ArrayBuffer> {
    if (this.#update instanceof Frame) {
      const out = new Uint8Array(new ArrayBuffer(this.bytes.length));
      const [carried] = Frame.rekey([this.#update], epoch);
      if (carried !== undefined) out.set(carried.bytes);
      return out;
    }
    return this.#update.rekey(epoch).encode();
  }
}
