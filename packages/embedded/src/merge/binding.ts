import type { ContainerKind } from "./operation";

/**
 * An opaque, field-scoped causal identity.
 *
 * @typeParam Scope Phantom type preventing identities from different fields from being mixed.
 * @typeParam Kind Phantom type preventing identities for different merge entities from being mixed.
 */
export interface Identity<Scope, Kind> {
  /** Binary identity bytes. Treat as opaque and retain with `key`. */
  readonly bytes: ArrayBuffer;
  /** Stable serialized identity used for equality and native requests. */
  readonly key: string;
  readonly __scope?: Scope;
  readonly __kind?: Kind;
}
/** Identity of one atomically authored group. */
export type GroupId<S> = Identity<S, "group">;
/** Identity of an operation inside a group. */
export type OperationId<S> = Identity<S, "operation">;
/** Identity of a tree node. */
export type NodeId<S> = Identity<S, "node">;
/** Identity of a sequence element. */
export type ElementId<S> = Identity<S, "element">;
/**
 * A stable boundary between merge elements, rather than a mutable numeric index.
 *
 * @typeParam S The field scope.
 * @typeParam K The ordered container family.
 */
export type Position<S, K extends "sequence" | "text" | "tree"> = Identity<S, `positionToken:${K}`>;
/**
 * A typed reference to a materialized merge container.
 *
 * @typeParam S The field scope.
 * @typeParam K The container family.
 */
export interface ContainerRef<S, K extends ContainerKind = ContainerKind> {
  readonly id: Identity<S, `container:${K}`>;
  readonly kind: K;
}
/**
 * Values that may be stored in a collaborative field container.
 *
 * @typeParam S The field scope carried by nested container references.
 */
export type FieldValue<S> =
  | null
  | boolean
  | string
  | bigint
  | number
  | ArrayBuffer
  | ContainerRef<S>
  | readonly FieldValue<S>[]
  | { readonly [key: string]: FieldValue<S> };
/**
 * Selects one scalar from a text insertion by operation and zero-based scalar offset.
 *
 * @typeParam S The field scope.
 */
export interface ScalarSelector<S> {
  readonly operationId: OperationId<S>;
  readonly scalarOffset: number;
}
/** Stable identity for a materialized text scalar. @typeParam S The field scope. */
export interface ScalarId<S> extends ScalarSelector<S>, Identity<S, "scalar"> {}
/**
 * Consecutive scalars one insertion wrote, `count` of them from `scalarOffset`. A read names its
 * scalars this way so a pasted paragraph is one run rather than one identity per character; the
 * scalar at offset `scalarOffset + k` is addressed as `{ operationId, scalarOffset: scalarOffset + k }`.
 *
 * @typeParam S The field scope.
 */
export interface ScalarRun<S> extends ScalarSelector<S> {
  readonly count: number;
}
/** Cursor pagination request for a field read. */
export interface PaginationOpts {
  /** Maximum entries requested. The backend may return fewer. */
  numItems: number;
  /** Cursor from the preceding page, or `null` for the first page. */
  cursor: string | null;
}
/**
 * One page of a deterministic field read.
 *
 * @typeParam T The materialized item type.
 */
export interface Page<T> {
  /** Entries in the requested order. */
  page: readonly T[];
  /** Whether no more entries follow `continueCursor`. */
  isDone: boolean;
  /** Cursor to supply for the next page. */
  continueCursor: string;
}
/** Current lifecycle and synchronization status for a bound field. */
/**
 * Materialized value and winning operation for one map key.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface MapEntry<S, V> {
  key: string;
  operationId: OperationId<S>;
  value: V;
}
/** Why an operation of a field renders nothing; `field.inert.list` names each one. */
export type InertReason =
  | "unknownReference"
  | "ownershipCycle"
  | "limitExceeded"
  | "targetNotLive"
  | "structuralIdentityNotLive"
  | "treeCycle"
  | "invalidTextMarkRange";
/** Args for a slot's contributions; `maximal` lists only the conflict. */
/**
 * Materialized value and winning operation for one cell.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface CellEntry<S, V> {
  operationId: OperationId<S>;
  value: V;
}
/**
 * What one read established about a cell, a map key, a set member, or the placement of a tree node
 * or a sequence element: the contribution that held it, or `null` when nothing did. A plan requires
 * it with `group.require(observation, "operation")`, so the group is admitted only while that exact
 * contribution still holds the slot.
 *
 * @typeParam S The field scope.
 */
export type Observation<S> = PointObservation<S> | RangeObservation<S>;
/** An observation of one slot, required by `"operation"`. @typeParam S The field scope. */
export type PointObservation<S> =
  | CellObservation<S>
  | MapObservation<S>
  | SetObservation<S>
  | TreeObservation<S>
  | SequenceObservation<S>;
/**
 * An observation of every member between two captured positions, required by `"members"`: the
 * group is admitted only while exactly those members, in that order, sit between the two gaps. An
 * insertion landing between them, or a member retracted, moved out, moved in, or reordered, breaks
 * it; an edit outside either gap does not.
 *
 * @typeParam S The field scope.
 */
export type RangeObservation<S> = SequenceRangeObservation<S> | TextRangeObservation<S>;
/** An observed cell. @typeParam S The field scope. */
export interface CellObservation<S> {
  readonly kind: "cell";
  /** The observed cell; `null` is the field's root. */
  readonly target: ContainerRef<S, "cell"> | null;
  readonly operationId: OperationId<S> | null;
}
/** An observed map key. @typeParam S The field scope. */
export interface MapObservation<S> {
  readonly kind: "map";
  /** The observed map; `null` is the field's root. */
  readonly target: ContainerRef<S, "map"> | null;
  readonly key: string;
  readonly operationId: OperationId<S> | null;
}
/** An observed set member. @typeParam S The field scope. */
export interface SetObservation<S> {
  readonly kind: "set";
  /** The observed set; `null` is the field's root. */
  readonly target: ContainerRef<S, "set"> | null;
  readonly member: FieldValue<S>;
  /** One live add of the member; the requirement holds while that add stays live. */
  readonly operationId: OperationId<S> | null;
}
/** An observed tree node. @typeParam S The field scope. */
export interface TreeObservation<S> {
  readonly kind: "tree";
  /** The observed tree; `null` is the field's root. */
  readonly target: ContainerRef<S, "tree"> | null;
  readonly node: NodeId<S>;
  /** The placement positioning the node, as a read reports it; `null` when it is absent. */
  readonly positionId: Identity<S, "position:tree"> | null;
}
/** An observed sequence element. @typeParam S The field scope. */
export interface SequenceObservation<S> {
  readonly kind: "sequence";
  /** The observed sequence; `null` is the field's root. */
  readonly target: ContainerRef<S, "sequence"> | null;
  readonly element: ElementId<S>;
  /** The placement positioning the element, as a read reports it; `null` when it is absent. */
  readonly positionId: Identity<S, "position:sequence"> | null;
}
/** An observed range of a sequence. @typeParam S The field scope. */
export interface SequenceRangeObservation<S> {
  readonly kind: "sequenceRange";
  /** The observed sequence; `null` is the field's root. */
  readonly target: ContainerRef<S, "sequence"> | null;
  readonly from: Position<S, "sequence">;
  readonly to: Position<S, "sequence">;
  /** The placements of the elements between the two gaps, in order. */
  readonly members: readonly Identity<S, "position:sequence">[];
}
/** An observed range of a text. @typeParam S The field scope. */
export interface TextRangeObservation<S> {
  readonly kind: "textRange";
  /** The observed text; `null` is the field's root. */
  readonly target: ContainerRef<S, "text"> | null;
  readonly from: Position<S, "text">;
  readonly to: Position<S, "text">;
  /** The scalars shown between the two gaps, in order. */
  readonly members: readonly ScalarId<S>[];
}
/**
 * A present set member with the live add a requirement names it by: the least by operation bytes,
 * so every replica holding the same adds names the same one.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface SetEntry<S, V> {
  operationId: OperationId<S>;
  value: V;
}
/**
 * Materialized sequence element with its stable element and placement identities.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface SequenceEntry<S, V> {
  id: ElementId<S>;
  positionId: Identity<S, "position:sequence">;
  value: V;
}
/** Read surface for a set container. @typeParam V The member type the set admits. */
/** The container whose materialized state changed, if it remains addressable. @typeParam S The field scope. */
/** Source event that produced a materialized field change. @typeParam S The field scope. */
/** A materialized field delta delivered to change observers. @typeParam S The field scope. */
/**
 * Materialized tree node with its parent and sibling-placement identities.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface TreeEntry<S, V> {
  id: NodeId<S>;
  parentNodeId: NodeId<S> | null;
  positionId: Identity<S, "position:tree">;
  value: V;
}
/** Read surface for marks attached to text scalars. @typeParam S The field scope. */
/**
 * A maximal span of consecutive scalars carrying the same marks, its scalars named as the runs
 * their insertions wrote them in.
 *
 * @typeParam S The field scope.
 */
export interface TextRun<S> {
  readonly text: string;
  readonly scalars: readonly ScalarRun<S>[];
  readonly marks: readonly { key: string; operationId: OperationId<S>; value: FieldValue<S> }[];
}
