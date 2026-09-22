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
export interface FieldStatus {
  /** `closed` is terminal; all operations subsequently reject. */
  lifecycle: "ready" | "closed";
  /** Whether locally authored work has not yet settled. */
  draft: boolean;
  /** Last field-level failure, if any. */
  error: { code?: string; message: string } | null;
}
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
/**
 * Materialized value and winning operation for one register.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface RegisterEntry<S, V> {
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
/**
 * Read surface for a register container.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface RegisterHandle<S, V> {
  /** Reads the current winning value, or `null` when no assignment survives. */
  get(): Promise<RegisterEntry<S, V> | null>;
}
/** Read surface for a set container. @typeParam V The member type the set admits. */
export interface SetHandle<_S, V> {
  has(args: { value: V }): Promise<boolean>;
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<V>>;
}
/**
 * Read surface for an ordered sequence container.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface SequenceHandle<S, V> {
  get(args: { id: ElementId<S> }): Promise<SequenceEntry<S, V> | null>;
  list(args: {
    position?: Position<S, "sequence">;
    paginationOpts: PaginationOpts;
  }): Promise<Page<SequenceEntry<S, V>>>;
  readonly position: PositionHandle<S, "sequence">;
}
/** The container whose materialized state changed, if it remains addressable. @typeParam S The field scope. */
export interface ChangedContainer<S> {
  kind: ContainerKind;
  ref: ContainerRef<S> | null;
}
/** Source event that produced a materialized field change. @typeParam S The field scope. */
export type ChangeOrigin<S> =
  | { type: "authoring" | "import"; groupId: GroupId<S>; groupKind: "ordinary" }
  | {
      type: "authoring" | "import";
      groupId: GroupId<S>;
      groupKind: "visibility";
      targetGroupId: GroupId<S>;
      visible: boolean;
    }
  | { type: "recovery"; groupId: GroupId<S>; action: "refusalRemove" }
  | { type: "restore"; previousEpoch: bigint; epoch: bigint }
  | { type: "baseline" };
type ChangeBase<S> = {
  version: bigint;
  isLast: boolean;
  origin: ChangeOrigin<S>;
  container: ChangedContainer<S>;
  owners: readonly ChangedContainer<S>[];
};
/** A materialized field delta delivered to change observers. @typeParam S The field scope. */
export type MaterializedChange<S> = ChangeBase<S> &
  (
    | { type: "reset" }
    | { type: "register"; value: RegisterEntry<S, FieldValue<S>> | null }
    | { type: "count"; value: bigint }
    | { type: "set"; value: FieldValue<S>; present: boolean }
    | { type: "map"; key: string; value: MapEntry<S, FieldValue<S>> | null }
    | {
        type: "sequence";
        left: ElementId<S> | null;
        right: ElementId<S> | null;
        removed: readonly ElementId<S>[];
        values: readonly SequenceEntry<S, FieldValue<S>>[];
      }
    | {
        type: "text";
        left: ScalarId<S> | null;
        right: ScalarId<S> | null;
        removed: readonly ScalarRun<S>[];
        values: readonly { text: string; scalars: readonly ScalarRun<S>[] }[];
      }
    | {
        type: "textMark";
        key: string;
        scalars: readonly ScalarRun<S>[];
        value: MapEntry<S, FieldValue<S>> | null;
      }
    | {
        type: "tree";
        nodeId: NodeId<S>;
        previous: TreeEntry<S, FieldValue<S>> | null;
        value: TreeEntry<S, FieldValue<S>> | null;
      }
    | { type: "container"; state: "active" | "dormant" }
  );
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
type Affinity = "left" | "right";
interface PositionHandle<S, K extends "sequence" | "text" | "tree"> {
  capture(
    args: { index: bigint; affinity: Affinity } & (K extends "tree"
      ? { parentNodeId: NodeId<S> | null }
      : object),
  ): Promise<Position<S, K>>;
}
/**
 * Read surface for a map container.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface MapHandle<S, V extends FieldValue<S>> {
  get(args: { key: string }): Promise<MapEntry<S, V> | null>;
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<MapEntry<S, V>>>;
}
/** Read surface for marks attached to text scalars. @typeParam S The field scope. */
export interface TextMarkHandle<S> {
  list(args: {
    scalarId: ScalarSelector<S>;
    paginationOpts: PaginationOpts;
  }): Promise<Page<{ key: string; operationId: OperationId<S>; value: FieldValue<S> }>>;
}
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
interface TextHandle<S> {
  get(args: { id: ScalarId<S> }): Promise<{ id: ScalarId<S>; value: string } | null>;
  list(args: {
    position?: Position<S, "text">;
    paginationOpts: PaginationOpts;
  }): Promise<Page<TextRun<S>>>;
  readonly position: PositionHandle<S, "text">;
  readonly mark: TextMarkHandle<S>;
}
/**
 * Read surface for a rooted ordered tree container.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface TreeHandle<S, V extends FieldValue<S>> {
  get(args: { id: NodeId<S> }): Promise<TreeEntry<S, V> | null>;
  list(args: {
    parentNodeId: NodeId<S> | null;
    position?: Position<S, "tree">;
    paginationOpts: PaginationOpts;
  }): Promise<Page<TreeEntry<S, V>>>;
  readonly position: PositionHandle<S, "tree">;
}
/**
 * Selects the typed operation surface for a known container kind.
 *
 * @typeParam S The field scope.
 * @typeParam K The container family.
 * @typeParam V The materialized value type.
 */
export type ContainerHandle<
  S,
  K extends ContainerKind,
  V extends FieldValue<S> = FieldValue<S>,
> = K extends "register"
  ? RegisterHandle<S, V>
  : K extends "set"
    ? SetHandle<S, V>
    : K extends "sequence"
      ? SequenceHandle<S, V>
      : K extends "map"
        ? MapHandle<S, V>
        : K extends "text"
          ? TextHandle<S>
          : K extends "tree"
            ? TreeHandle<S, V>
            : { get(): Promise<bigint> };
