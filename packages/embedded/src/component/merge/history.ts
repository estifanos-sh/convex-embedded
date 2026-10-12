import type { Context, Paths } from "../../merge/clock.js";
import type { Frame } from "../../merge/frame.js";
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { binary, buffer, unbuffer } from "../../merge/identity.js";
import type { ContainerKind, Operation } from "../../merge/model.js";
import { CONTAINER_KINDS, OPERATION_TYPES } from "../../merge/operation.js";
import { decodeOperationText, operationGroup, operationOrdinal } from "../../merge/frame.js";

/**
 * What admission reads of one operation another group carries: its type and the structure it
 * names, never a value. A text insertion is known by how many scalars it writes, not their text.
 */
export interface Fact {
  readonly type: Operation["type"];
  /** The container it writes; absent for a create and a visibility control. */
  readonly containerId?: string;
  /** The kind a create makes. */
  readonly kind?: ContainerKind;
  /** The parent a tree placement names. */
  readonly parentNodeId?: string | null;
  /** The scalars a text insertion writes. */
  readonly scalars?: number;
  /** The nesting level a create's container renders at: see `Depth`. */
  readonly depth?: number;
}

/** One group as admission reads it: identity, the facts of each operation, and its identity's digest. */
export interface Known {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
  readonly operations: readonly Fact[];
  readonly digest: string;
}

/** The fact a stored row spells, or `undefined` when it names no operation type or kind. */
export function storedFact(input: {
  readonly type: string;
  readonly containerId?: ArrayBuffer;
  readonly kind?: string;
  readonly parentNodeId?: ArrayBuffer | null;
  readonly scalars?: number;
  readonly depth?: number;
}): Fact | undefined {
  const type = OPERATION_TYPES.find((each) => each === input.type);
  const kind = CONTAINER_KINDS.find((each) => each === input.kind);
  if (type === undefined || (input.kind !== undefined && kind === undefined)) return undefined;
  return {
    type,
    ...(input.containerId === undefined ? {} : { containerId: unbuffer(input.containerId) }),
    ...(kind === undefined ? {} : { kind }),
    ...(input.parentNodeId === undefined
      ? {}
      : { parentNodeId: input.parentNodeId === null ? null : unbuffer(input.parentNodeId) }),
    ...(input.scalars === undefined ? {} : { scalars: input.scalars }),
    ...(input.depth === undefined ? {} : { depth: input.depth }),
  };
}

/** A fact as a group row stores it, its ids as bytes. */
export function storableFact(fact: Fact) {
  return {
    type: fact.type,
    ...(fact.containerId === undefined ? {} : { containerId: buffer(fact.containerId) }),
    ...(fact.kind === undefined ? {} : { kind: fact.kind }),
    ...(fact.parentNodeId === undefined
      ? {}
      : { parentNodeId: fact.parentNodeId === null ? null : buffer(fact.parentNodeId) }),
    ...(fact.scalars === undefined ? {} : { scalars: fact.scalars }),
    ...(fact.depth === undefined ? {} : { depth: fact.depth }),
  };
}

export function factOf(operation: Operation): Fact {
  switch (operation.type) {
    case "containerCreate":
      return { type: operation.type, kind: operation.kind };
    case "treeInsert":
    case "treeMove":
      return {
        type: operation.type,
        containerId: operation.containerId,
        parentNodeId: operation.parentNodeId,
      };
    case "textInsert":
      return {
        type: operation.type,
        containerId: operation.containerId,
        scalars: Array.from(operation.text).length,
      };
    default:
      return { type: operation.type, containerId: operation.containerId };
  }
}

/** A group as admission reads it; `depths` gives each container it creates its render depth. */
export function knownOf(frame: Frame, depths: ReadonlyMap<string, number> = new Map()): Known {
  const { group } = frame;
  return {
    id: group.id,
    actorId: group.actorId,
    counter: group.counter,
    operations: group.operations.map((operation) => {
      const fact = factOf(operation);
      const depth = depths.get(operation.id);
      return depth === undefined ? fact : { ...fact, depth };
    }),
    digest: binary(new Hasher(Domain.FRAME_IDENTITY).fixed(frame.identity).finish()),
  };
}

/** The group an operation identity belongs to. */
export const groupOf = operationGroup;

/** The ordinal an operation id spells, or -1 when it spells none. */
export const ordinalOf = (operation: string): number =>
  decodeOperationText(operation) === undefined ? -1 : operationOrdinal(operation);

/** A group a history holds, and whether it is withheld until its context arrives. */
export interface Held {
  readonly known: Known;
  readonly withheld: boolean;
}

/**
 * What admission reads of a field's history: one group at a time, by its identity. A history that
 * cannot say what a group it holds carries throws {@link Unanswerable}, and the caller asks one
 * that holds the whole field.
 */
export interface History {
  /** The canonical lineage key every group of the field names, as a byte string. */
  readonly lineage: string;
  /** A group this history holds, withheld or placed. */
  held(groupId: string): Held | undefined;
  /** The height a placed group stands at; `undefined` for a group not placed. */
  height(groupId: string): bigint | undefined;
  /**
   * The context a placed group was authored against: what a witness naming it as its base is
   * rebuilt from, and what the closure law checks a change against.
   */
  cut(groupId: string): Context | undefined;
  /** The leaf paths already hashed, which a context resolved here attaches instead of hashing. */
  readonly paths: Paths;
}

/** Thrown by a history asked for a group it holds but cannot read. */
export class Unanswerable extends Error {}
