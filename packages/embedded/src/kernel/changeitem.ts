/**
 * The canonical bytes of one materialized change.
 *
 * These are what the journal stores and what the overflow meter measures. That second use is why
 * they are a codec rather than a convenience: the 256-item and 256-KiB bounds are applied to the
 * complete version before any row is written, and they are applied to *these* bytes. A meter over
 * anything else — an item count, a caller's estimate, a JSON rendering — would let a version that
 * crosses the bound be written and then noticed.
 *
 * A change is an after-image, not an operation. It says what the container now holds and which
 * authored group is responsible; it carries no causal payload, and nothing here can be replayed
 * into another replica (`law:crdt-binding-recovery`).
 */

import { concat } from "./identity.js";

const encoder = new TextEncoder();

export const CHANGE_TYPES = [
  "reset",
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "textMark",
  "tree",
  "container",
] as const;
export type ChangeType = (typeof CHANGE_TYPES)[number];

export const CONTAINER_KINDS = [
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
] as const;
export type ChangedContainerKind = (typeof CONTAINER_KINDS)[number];

/** Owner depth is bounded at 64, so the path plus the root is at most 65 entries. */
export const OWNER_DEPTH_MAX = 64;

export type ChangeItemRejection = "ownerDepth" | "unknownKind" | "unknownType" | "limitExceeded";

export class ChangeItemError extends Error {
  constructor(
    readonly rejection: ChangeItemRejection,
    detail?: string,
  ) {
    super(detail === undefined ? rejection : `${rejection}: ${detail}`);
    this.name = "ChangeItemError";
  }
}

function refuse(rejection: ChangeItemRejection, detail?: string): never {
  throw new ChangeItemError(rejection, detail);
}

const u8 = (value: number): Uint8Array => Uint8Array.of(value);

const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

/** Minimal LEB128, matching the production body codec: a redundant continuation byte is invalid. */
export const vu32 = (value: number): Uint8Array => {
  if (!Number.isSafeInteger(value) || value < 0) refuse("limitExceeded", `${value}`);
  const bytes: number[] = [];
  let rest = value;
  do {
    const byte = rest & 0x7f;
    rest >>>= 7;
    bytes.push(rest === 0 ? byte : byte | 0x80);
  } while (rest !== 0);
  return Uint8Array.from(bytes);
};

/** A framed UTF-8 string: byte length then bytes, never a code-unit count. */
export const string = (value: string): Uint8Array => {
  const utf8 = encoder.encode(value);
  return concat(vu32(utf8.length), utf8);
};

const nullable = (present: Uint8Array | null): Uint8Array =>
  present === null ? u8(0x00) : concat(u8(0x01), present);

/**
 * The value codec's tags, in its declaration order.
 *
 * `float` is spelled by its exact IEEE bits rather than by a decimal rendering, because a decimal
 * that round-trips through a parser is a different value on a different platform and a change item
 * is compared byte for byte across replicas.
 */
export type CrdtChangeValue =
  | { readonly type: "null" }
  | { readonly type: "boolean"; readonly value: boolean }
  | { readonly type: "string"; readonly value: string }
  | { readonly type: "integer"; readonly value: string }
  | { readonly type: "float"; readonly bits: string }
  | { readonly type: "bytes"; readonly base64: string }
  | { readonly type: "container"; readonly containerId: string; readonly kind: string }
  | { readonly type: "array"; readonly items: readonly CrdtChangeValue[] }
  | {
      readonly type: "object";
      readonly entries: readonly { readonly key: string; readonly value: CrdtChangeValue }[];
    };

const fromHexBytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

const fromBase64 = (text: string): Uint8Array =>
  Uint8Array.from(globalThis.atob(text), (character) => character.codePointAt(0)!);

/** A bare signed magnitude: a descriptor byte then minimal big-endian bytes, with no value tag. */
export const bigintBody = (value: bigint): Uint8Array => {
  if (value === 0n) return u8(0x00);
  const negative = value < 0n;
  let magnitude = negative ? -value : value;
  const bytes: number[] = [];
  while (magnitude > 0n) {
    bytes.unshift(Number(magnitude & 0xffn));
    magnitude >>= 8n;
  }
  return concat(u8((negative ? 0x80 : 0x00) | bytes.length), Uint8Array.from(bytes));
};

export const value = (item: CrdtChangeValue, identity: (id: string) => Uint8Array): Uint8Array => {
  switch (item.type) {
    case "null":
      return u8(0x00);
    case "boolean":
      return u8(item.value ? 0x02 : 0x01);
    case "string":
      return concat(u8(0x03), string(item.value));
    case "integer":
      return concat(u8(0x04), bigintBody(BigInt(item.value)));
    case "float":
      return concat(u8(0x05), fromHexBytes(item.bits));
    case "bytes": {
      const bytes = fromBase64(item.base64);
      return concat(u8(0x06), vu32(bytes.length), bytes);
    }
    case "container":
      // A container value carries the operation that created it and nothing else; the kind is a
      // property of that container, not a second declaration travelling beside every reference.
      return concat(u8(0x07), identity(item.containerId));
    case "array":
      return concat(
        u8(0x08),
        vu32(item.items.length),
        ...item.items.map((each) => value(each, identity)),
      );
    case "object":
      return concat(
        u8(0x09),
        vu32(item.entries.length),
        ...item.entries.flatMap((entry) => [string(entry.key), value(entry.value, identity)]),
      );
  }
};

/**
 * An exact materialized count: sign, then a minimal magnitude.
 *
 * This is the sum, never the authored delta's fixed-width descriptor. A materialized count is an
 * unbounded exact integer, and spelling it as a delta would cap it at the width one contribution
 * happens to use.
 */
export const exactCount = (total: bigint): Uint8Array => {
  if (total === 0n) return concat(u8(0x00), vu32(0));
  const negative = total < 0n;
  let magnitude = negative ? -total : total;
  const bytes: number[] = [];
  while (magnitude > 0n) {
    bytes.unshift(Number(magnitude & 0xffn));
    magnitude >>= 8n;
  }
  return concat(u8(negative ? 0x02 : 0x01), vu32(bytes.length), Uint8Array.from(bytes));
};

export type ChangedContainer = {
  readonly kind: ChangedContainerKind;
  /** `null` is the schema-typed root; anything else is the operation that created the container. */
  readonly ref: string | null;
};

export type ChangeOrigin =
  | { readonly type: "authoring"; readonly groupKind: "ordinary"; readonly groupId: string }
  | {
      readonly type: "authoring";
      readonly groupKind: "visibility";
      readonly groupId: string;
      readonly targetGroupId: string;
      readonly visible: boolean;
    }
  | { readonly type: "import"; readonly groupKind: "ordinary"; readonly groupId: string }
  | {
      readonly type: "import";
      readonly groupKind: "visibility";
      readonly groupId: string;
      readonly targetGroupId: string;
      readonly visible: boolean;
    }
  | { readonly type: "recovery"; readonly groupId: string; readonly action: "refusalRemove" }
  | { readonly type: "restore"; readonly previousEpoch: string; readonly epoch: string }
  | { readonly type: "baseline" };

/**
 * How an identity spelled in the corpus becomes its production bytes.
 *
 * Group, operation, element, node, position and scalar ids are all derived from an actor and a
 * counter, so one resolver serves them all; the widths differ and the caller's grammar says which
 * is expected at each position.
 */
export type IdentityResolver = {
  readonly group: (id: string) => Uint8Array;
  readonly operation: (id: string) => Uint8Array;
  readonly scalar: (id: string) => Uint8Array;
};

const originBytes = (origin: ChangeOrigin, ids: IdentityResolver): Uint8Array => {
  switch (origin.type) {
    case "authoring":
      return origin.groupKind === "ordinary"
        ? concat(u8(0x00), ids.group(origin.groupId))
        : concat(
            u8(0x01),
            ids.group(origin.groupId),
            ids.group(origin.targetGroupId),
            u8(origin.visible ? 0x01 : 0x00),
          );
    case "import":
      return origin.groupKind === "ordinary"
        ? concat(u8(0x02), ids.group(origin.groupId))
        : concat(
            u8(0x03),
            ids.group(origin.groupId),
            ids.group(origin.targetGroupId),
            u8(origin.visible ? 0x01 : 0x00),
          );
    case "recovery":
      // `refusalRemove` is the only action, so the variant tag carries it and it costs no byte.
      return concat(u8(0x04), ids.group(origin.groupId));
    case "restore":
      return concat(u8(0x05), u64be(BigInt(origin.previousEpoch)), u64be(BigInt(origin.epoch)));
    case "baseline":
      return u8(0x06);
  }
};

const containerBytes = (container: ChangedContainer, ids: IdentityResolver): Uint8Array => {
  const kind = CONTAINER_KINDS.indexOf(container.kind);
  if (kind < 0) refuse("unknownKind", container.kind);
  const address =
    container.ref === null ? u8(0x00) : concat(u8(0x01), ids.operation(container.ref));
  return concat(address, u8(kind));
};

export type ChangeItem = {
  readonly type: ChangeType;
  readonly version: string;
  readonly isLast: boolean;
  readonly origin: ChangeOrigin;
  readonly container: ChangedContainer;
  /** Root through immediate parent; the changed container itself is excluded. */
  readonly owners: readonly ChangedContainer[];
} & Record<string, unknown>;

const payloadBytes = (item: ChangeItem, ids: IdentityResolver): Uint8Array => {
  const read = <T>(name: string): T => item[name] as T;
  const entryValue = (entry: { value: CrdtChangeValue }): Uint8Array =>
    value(entry.value, ids.operation);

  switch (item.type) {
    case "reset":
      return new Uint8Array();
    case "register": {
      const entry = read<{ operationId: string; value: CrdtChangeValue } | null>("value");
      return nullable(
        entry === null ? null : concat(ids.operation(entry.operationId), entryValue(entry)),
      );
    }
    case "count":
      return exactCount(BigInt(read<string>("value")));
    case "set":
      return concat(
        value(read<CrdtChangeValue>("value"), ids.operation),
        u8(read<boolean>("present") ? 0x01 : 0x00),
      );
    case "map": {
      const entry = read<{ key: string; operationId: string; value: CrdtChangeValue } | null>(
        "value",
      );
      return concat(
        string(read<string>("key")),
        nullable(
          entry === null
            ? null
            : // The key repeats the change's own selector: an entry encodes every declared field.
              concat(string(entry.key), ids.operation(entry.operationId), entryValue(entry)),
        ),
      );
    }
    case "sequence": {
      const removed = read<string[]>("removed");
      const values = read<{ id: string; positionId: string; value: CrdtChangeValue }[]>("values");
      return concat(
        nullable(read<string | null>("left") === null ? null : ids.operation(read<string>("left"))),
        nullable(
          read<string | null>("right") === null ? null : ids.operation(read<string>("right")),
        ),
        vu32(removed.length),
        ...removed.map((id) => ids.operation(id)),
        vu32(values.length),
        ...values.map((entry) =>
          concat(ids.operation(entry.id), ids.operation(entry.positionId), entryValue(entry)),
        ),
      );
    }
    case "text": {
      const removed = read<string[]>("removed");
      const runs = read<{ text: string; scalarIds: string[] }[]>("values");
      return concat(
        nullable(read<string | null>("left") === null ? null : ids.scalar(read<string>("left"))),
        nullable(read<string | null>("right") === null ? null : ids.scalar(read<string>("right"))),
        vu32(removed.length),
        ...removed.map((id) => ids.scalar(id)),
        vu32(runs.length),
        ...runs.map((run) =>
          // The scalar count is Unicode scalars, so an astral character contributes four UTF-8
          // bytes and exactly one id — the two lengths are deliberately not the same number.
          concat(
            string(run.text),
            vu32(run.scalarIds.length),
            ...run.scalarIds.map((id) => ids.scalar(id)),
          ),
        ),
      );
    }
    case "textMark": {
      const scalarIds = read<string[]>("scalarIds");
      const mark = read<{ key: string; operationId: string; value: CrdtChangeValue } | null>(
        "value",
      );
      return concat(
        string(read<string>("key")),
        vu32(scalarIds.length),
        ...scalarIds.map((id) => ids.scalar(id)),
        nullable(
          mark === null
            ? null
            : concat(string(mark.key), ids.operation(mark.operationId), entryValue(mark)),
        ),
      );
    }
    case "tree": {
      const entry = (
        node: {
          id: string;
          parentNodeId: string | null;
          positionId: string;
          value: CrdtChangeValue;
        } | null,
      ): Uint8Array | null =>
        node === null
          ? null
          : concat(
              ids.operation(node.id),
              nullable(node.parentNodeId === null ? null : ids.operation(node.parentNodeId)),
              ids.operation(node.positionId),
              value(node.value, ids.operation),
            );
      return concat(
        ids.operation(read<string>("nodeId")),
        nullable(entry(read("previous"))),
        nullable(entry(read("value"))),
      );
    }
    case "container":
      return u8(read<string>("state") === "dormant" ? 0x01 : 0x00);
  }
};

export const encodeChangeItem = (item: ChangeItem, ids: IdentityResolver): Uint8Array => {
  const type = CHANGE_TYPES.indexOf(item.type);
  if (type < 0) refuse("unknownType", item.type);
  // The root is one entry beyond the dynamic depth bound, so the path holds at most 65.
  if (item.owners.length > OWNER_DEPTH_MAX + 1) {
    refuse("ownerDepth", `${item.owners.length} exceeds ${OWNER_DEPTH_MAX + 1}`);
  }
  return concat(
    u8(type),
    u64be(BigInt(item.version)),
    u8(item.isLast ? 0x01 : 0x00),
    originBytes(item.origin, ids),
    containerBytes(item.container, ids),
    u8(item.owners.length),
    ...item.owners.map((owner) => containerBytes(owner, ids)),
    payloadBytes(item, ids),
  );
};
