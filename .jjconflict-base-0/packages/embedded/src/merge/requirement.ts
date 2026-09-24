/**
 * The requirement codec: one predicate a group asks admission to confirm on the field it lands in.
 *
 * `0x12 || address || selector || holds || operation?`. A selector is `0x00` for a cell, `0x01`
 * with a framed UTF-8 key for one key of a map, `0x02` with the canonical value of one set member,
 * `0x03` with a node id for one tree node, or `0x04` with an element id for one sequence element;
 * a node or element is held by its current placement. `holds` is `0x00`, operation identity: the
 * slot is still held by exactly the named operation, or by none when it is absent.
 *
 * `0x05` (sequence) and `0x06` (text) select a range between two stable boundaries, each
 * `affinity || anchor`, and hold by `0x01`, members: the visible members between the boundaries
 * are exactly the listed placements or scalars, in order, at most sixty-four of them.
 * Requirements trail a group's contributions and never merge; `crates/merge/src/wire.rs` reads the
 * same bytes the same way.
 */

import { framed, optional, u8, vu32, type ByteReader } from "./bytes.js";
import { concat, hex } from "./identity.js";
import { refuse } from "./refusal.js";
import { Value, type MergeValue } from "./value.js";

const OPERATION_ID_BYTES = 25;
const SCALAR_ID_BYTES = 27;
const ACTOR_BYTES = 16;
const MAX_SCALAR_OFFSET = 32_767;
/** A range is observed like a page: the same item bound. */
export const MAX_RANGE_MEMBERS = 64;

export const REQUIREMENT_TAG = 0x12;

/**
 * One end of a range: a stable gap beside an anchor, never an index. `left` sticks to the member
 * before the gap and `right` to the member after it; `start` and `end` are the container's ends.
 * The anchor is a placement for a sequence and a scalar for text.
 */
export interface Boundary {
  readonly affinity: "left" | "right";
  readonly anchor: "start" | "end" | Uint8Array;
}

export type PointSelector =
  | { readonly kind: "cell" }
  | { readonly kind: "map"; readonly key: string }
  | { readonly kind: "set"; readonly member: MergeValue }
  | { readonly kind: "node"; readonly node: Uint8Array }
  | { readonly kind: "element"; readonly element: Uint8Array };

export type RangeSelector =
  | { readonly kind: "sequenceRange"; readonly from: Boundary; readonly to: Boundary }
  | { readonly kind: "textRange"; readonly from: Boundary; readonly to: Boundary };

export type RequirementSelector = PointSelector | RangeSelector;

export type Requirement =
  | {
      /** The container, or `null` for the field's root. */
      readonly address: Uint8Array | null;
      readonly selector: PointSelector;
      readonly holds: "operation";
      /** The operation that must hold the selection, or `null` when it must be absent. */
      readonly operation: Uint8Array | null;
    }
  | {
      readonly address: Uint8Array | null;
      readonly selector: RangeSelector;
      readonly holds: "members";
      /** The placements (sequence) or scalars (text) between the boundaries, in order. */
      readonly members: readonly Uint8Array[];
    };

const utf8 = new TextDecoder("utf-8", { fatal: true });
const encoder = new TextEncoder();

const identity = (reader: ByteReader): Uint8Array => {
  const bytes = reader.take(OPERATION_ID_BYTES);
  if (bytes.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
  return bytes;
};

const scalarIdentity = (reader: ByteReader): Uint8Array => {
  const bytes = reader.take(SCALAR_ID_BYTES);
  if (bytes.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
  if (
    ((bytes[OPERATION_ID_BYTES] ?? 0) << 8) + (bytes[OPERATION_ID_BYTES + 1] ?? 0) >
    MAX_SCALAR_OFFSET
  )
    refuse("scalarOffsetOverflow");
  return bytes;
};

const memberOf = (kind: RangeSelector["kind"]) =>
  kind === "sequenceRange" ? identity : scalarIdentity;

const readBoundary = (reader: ByteReader, kind: RangeSelector["kind"]): Boundary => {
  const side = reader.byte();
  if (side !== 0x00 && side !== 0x01) refuse("unknownTag");
  const affinity = side === 0x00 ? "left" : "right";
  const tag = reader.byte();
  if (tag === 0x02) return Object.freeze({ affinity, anchor: memberOf(kind)(reader) });
  if (tag !== 0x00 && tag !== 0x01) refuse("unknownTag");
  const anchor = tag === 0x00 ? "start" : "end";
  if ((anchor === "start") !== (affinity === "left")) refuse("nonCanonical");
  return Object.freeze({ affinity, anchor });
};

const boundary = ({ affinity, anchor }: Boundary): Uint8Array =>
  concat(
    u8(affinity === "left" ? 0x00 : 0x01),
    anchor === "start" ? u8(0x00) : anchor === "end" ? u8(0x01) : concat(u8(0x02), anchor),
  );

const readMembers = (reader: ByteReader, kind: RangeSelector["kind"]): readonly Uint8Array[] => {
  const count = reader.vu32();
  if (count > MAX_RANGE_MEMBERS) refuse("limitExceeded", "rangeMembers");
  const members: Uint8Array[] = [];
  const seen = new Set<string>();
  for (let at = 0; at < count; at += 1) {
    const member = memberOf(kind)(reader);
    if (seen.has(hex(member))) refuse("nonCanonical");
    seen.add(hex(member));
    members.push(member);
  }
  return Object.freeze(members);
};

const readSelector = (reader: ByteReader): RequirementSelector => {
  const tag = reader.byte();
  if (tag === 0x05 || tag === 0x06) {
    const kind = tag === 0x05 ? "sequenceRange" : "textRange";
    return Object.freeze({
      kind,
      from: readBoundary(reader, kind),
      to: readBoundary(reader, kind),
    });
  }
  if (tag === 0x00) return Object.freeze({ kind: "cell" });
  if (tag === 0x02) return Object.freeze({ kind: "set", member: Value.decode(reader) });
  if (tag === 0x03) return Object.freeze({ kind: "node", node: identity(reader) });
  if (tag === 0x04) return Object.freeze({ kind: "element", element: identity(reader) });
  if (tag !== 0x01) refuse("unknownTag");
  const bytes = reader.take(reader.vu32());
  let key: string;
  try {
    key = utf8.decode(bytes);
  } catch {
    refuse("invalidUtf8");
  }
  return Object.freeze({ kind: "map", key });
};

const selector = (selection: RequirementSelector): Uint8Array => {
  switch (selection.kind) {
    case "cell":
      return u8(0x00);
    case "map":
      return concat(u8(0x01), framed(encoder.encode(selection.key)));
    case "set":
      return concat(u8(0x02), Value.encode(selection.member));
    case "node":
      return concat(u8(0x03), selection.node);
    case "element":
      return concat(u8(0x04), selection.element);
    case "sequenceRange":
    case "textRange":
      return concat(
        u8(selection.kind === "sequenceRange" ? 0x05 : 0x06),
        boundary(selection.from),
        boundary(selection.to),
      );
  }
};

export const Requirement = {
  /** One record whose tag the caller has already consumed. */
  decode(reader: ByteReader): Requirement {
    const marker = reader.byte();
    if (marker !== 0x00 && marker !== 0x01) refuse("unknownTag");
    const address = marker === 0x00 ? null : identity(reader);
    const selection = readSelector(reader);
    const holds = reader.byte();
    if (holds !== 0x00 && holds !== 0x01) refuse("unknownTag");
    if (selection.kind === "sequenceRange" || selection.kind === "textRange") {
      if (holds !== 0x01) refuse("nonCanonical");
      return Object.freeze({
        address,
        selector: selection,
        holds: "members",
        members: readMembers(reader, selection.kind),
      });
    }
    if (holds !== 0x00) refuse("nonCanonical");
    const present = reader.byte();
    if (present !== 0x00 && present !== 0x01) refuse("nonCanonical");
    return Object.freeze({
      address,
      selector: selection,
      holds: "operation",
      operation: present === 0x00 ? null : identity(reader),
    });
  },

  encode(requirement: Requirement): Uint8Array {
    return concat(
      u8(REQUIREMENT_TAG),
      optional(requirement.address),
      selector(requirement.selector),
      requirement.holds === "members"
        ? concat(u8(0x01), vu32(requirement.members.length), ...requirement.members)
        : concat(u8(0x00), optional(requirement.operation)),
    );
  },

  /** What a requirement selects, spelled so two requirements on one selection spell it alike. */
  target(requirement: Requirement): string {
    const address = requirement.address === null ? "" : hex(requirement.address);
    return `${address}/${hex(selector(requirement.selector))}`;
  },
};
