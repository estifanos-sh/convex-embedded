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
 * A present set member with one live add: the least by operation bytes,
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
