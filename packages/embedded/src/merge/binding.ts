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
/** Why an operation of a field renders nothing; `field.inert.list` names each one. */
export type InertReason =
  | "unknownReference"
  | "ownershipCycle"
  | "limitExceeded"
  | "targetNotLive"
  | "structuralIdentityNotLive"
  | "treeCycle"
  | "invalidTextMarkRange";
/**
 * One operation of a field that renders nothing, and why. For a reference the render could not
 * follow, `operationId` is the operation the reference names; for an edit whose container a
 * concurrent group retired, or a tree operation that holds no place, it is that operation. A
 * `treeCycle` entry is a placement the cycle law discarded; its node still renders elsewhere. An
 * `invalidTextMarkRange` entry is a mark whose named run skips a scalar its author held; it applies
 * nothing.
 *
 * @typeParam S The field scope.
 */
export interface InertEntry<S> {
  readonly operationId: OperationId<S>;
  readonly reason: InertReason;
}
/**
 * How one contribution to a slot stands, decided by that contribution alone: `current` renders,
 * `concurrent` is maximal but not preferred by the default projection, `replaced` was seen by a live
 * contribution's author, `retracted` is covered by a retraction, and `discarded` is a placement that
 * holds no place: a tree placement the cycle law refused, a sequence placement stranded because its
 * anchor left the field, or a move of an element or node no insert introduces. A mark's
 * disposition is decided per scalar.
 */
export type Disposition = "current" | "concurrent" | "replaced" | "retracted" | "discarded";
/**
 * One retained contribution to a slot, with the group that authored it.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface Contribution<S, V> {
  readonly operationId: OperationId<S>;
  readonly groupId: GroupId<S>;
  readonly key: string | null;
  /**
   * `null` for a move, which places an existing element or node, and for a mark retraction, which
   * contributes its key's absence.
   */
  readonly value: V | null;
  readonly disposition: Disposition;
}
/**
 * A page of a slot's contributions. `basis` seals the snapshot and the whole listing, the same on
 * every page of it; `total` counts the listing, so a page is complete only when it holds `total`.
 */
export interface ContributionPage<S, V> extends Page<Contribution<S, V>> {
  readonly basis: string;
  readonly total: bigint;
}
/** Args for a slot's contributions; `maximal` lists only the conflict. */
export interface ContributionListArgs {
  paginationOpts: PaginationOpts;
  maximal?: boolean;
}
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
 * The slot `field.observation.get` reads: a cell, one key of a map, one member of a set, one node
 * of a tree, one element of a sequence, or the members of a sequence or text between two captured
 * positions. `null` is the root. A range holds at most a page, sixty-four members; a wider range
 * is refused when observed rather than cut short.
 */
export type ObservationSelector<S> =
  | { readonly cell: ContainerRef<S, "cell"> | null }
  | { readonly map: ContainerRef<S, "map"> | null; readonly key: string }
  | { readonly set: ContainerRef<S, "set"> | null; readonly member: FieldValue<S> }
  | { readonly tree: ContainerRef<S, "tree"> | null; readonly node: NodeId<S> }
  | { readonly sequence: ContainerRef<S, "sequence"> | null; readonly element: ElementId<S> }
  | {
      readonly sequence: ContainerRef<S, "sequence"> | null;
      readonly range: {
        readonly from: Position<S, "sequence">;
        readonly to: Position<S, "sequence">;
      };
    }
  | {
      readonly text: ContainerRef<S, "text"> | null;
      readonly range: { readonly from: Position<S, "text">; readonly to: Position<S, "text"> };
    };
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
/**
 * Read surface for a cell container.
 *
 * @typeParam S The field scope.
 * @typeParam V The materialized value type.
 */
export interface CellHandle<S, V> {
  /** Reads the current winning value, or `null` when no assignment survives. */
  get(): Promise<CellEntry<S, V> | null>;
  readonly operation: {
    list(args: ContributionListArgs): Promise<ContributionPage<S, V>>;
  };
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
  /** One element's placements: its insert and every move of it. */
  readonly operation: {
    list(args: ContributionListArgs & { id: ElementId<S> }): Promise<ContributionPage<S, V>>;
  };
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
    | { type: "cell"; value: CellEntry<S, FieldValue<S>> | null }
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
  readonly operation: {
    list(args: ContributionListArgs & { key: string }): Promise<ContributionPage<S, V>>;
  };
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
  /**
   * One scalar's marks on one key: every mark naming the scalar, and every mark whose window covers
   * it and whose author had not seen its insertion, each with its disposition on this scalar. A
   * mark basis seals the key and the conflict, not the scalar, so it resolves every scalar of a run
   * with the same conflict.
   */
  readonly operation: {
    list(
      args: ContributionListArgs & { scalarId: ScalarSelector<S>; key: string },
    ): Promise<ContributionPage<S, FieldValue<S>>>;
  };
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
  /** One node's placements: its insert and every move of it, the cycle law's refusals included. */
  readonly operation: {
    list(args: ContributionListArgs & { id: NodeId<S> }): Promise<ContributionPage<S, V>>;
  };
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
> = K extends "cell"
  ? CellHandle<S, V>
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
