import { CONTAINER_KINDS, type ContainerKind } from "./operation";
import { getScheduler } from "../lib/time";
import {
  cause,
  identityOf,
  type Address,
  type Args,
  type Method,
  type Request,
  type Result,
} from "./wire";
import {
  createPlanGroup,
  type Plan,
  type PlanExecution,
  type PlanGroup,
  type PlanResult,
  type ResolvePlanResult,
} from "./plan";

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
declare const epochBrand: unique symbol;
/** Monotonically increasing field generation; a changed value invalidates existing handles. */
export type Epoch = bigint & { readonly [epochBrand]: true };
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
  dirty: boolean;
  /** Last field-level failure, if any. */
  error: { code?: string; message: string } | null;
  /** Number of retained rejected groups. */
  refused: number;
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
interface SetHandle<_S, V> {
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
/** Reason authoritative processing rejected a previously authored group. */
export type GroupRejectionCode =
  | "identityConflict"
  | "staleEpoch"
  | "limitExceeded"
  | "dependencyRejected"
  | "dependencyExcluded"
  | "invalidGroup"
  | "bundleRejected";
/** A rejected group retained for inspection or explicit recovery removal. @typeParam S The field scope. */
export interface Refusal<S> {
  id: GroupId<S>;
  code: GroupRejectionCode;
  cause: NonNullable<FieldStatus["error"]>;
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
        removed: readonly ScalarId<S>[];
        values: readonly { text: string; scalarIds: readonly ScalarId<S>[] }[];
      }
    | {
        type: "textMark";
        key: string;
        scalarIds: readonly ScalarId<S>[];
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
  locate(args: {
    position: Position<S, K>;
  }): Promise<K extends "tree" ? { parentNodeId: NodeId<S> | null; index: bigint } : bigint>;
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
  get(args: {
    scalarId: ScalarSelector<S>;
    key: string;
  }): Promise<{ key: string; operationId: OperationId<S>; value: FieldValue<S> } | null>;
  list(args: {
    scalarId: ScalarSelector<S>;
    paginationOpts: PaginationOpts;
  }): Promise<Page<{ key: string; operationId: OperationId<S>; value: FieldValue<S> }>>;
}
interface TextHandle<S> {
  get(args: { id: ScalarId<S> }): Promise<{ id: ScalarId<S>; value: string } | null>;
  list(args: {
    position?: Position<S, "text">;
    paginationOpts: PaginationOpts;
  }): Promise<Page<{ text: string; scalarIds: readonly ScalarId<S>[] }>>;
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
type SupportedKind = ContainerKind;
const kinds: readonly ContainerKind[] = CONTAINER_KINDS;
/**
 * Selects the typed operation surface for a known container kind.
 *
 * @typeParam S The field scope.
 * @typeParam K The container family.
 * @typeParam V The materialized value type.
 */
export type ContainerHandle<
  S,
  K extends SupportedKind,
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
type Token = Identity<unknown, unknown>;
/** @internal */
export interface FieldBackend<S = unknown> {
  epoch(): bigint;
  execute(plan: Plan): Promise<PlanExecution>;
  read<K extends ContainerKind, M extends Method<K>>(
    request: Request<S, K, M>,
  ): Promise<Result<S, K, M>>;
  changes(paginationOpts: PaginationOpts): Promise<Page<MaterializedChange<S>>>;
  readonly refusal: {
    get(id: GroupId<S>): Promise<Refusal<S> | null>;
    list(paginationOpts: PaginationOpts): Promise<Page<Refusal<S>>>;
    remove(id: GroupId<S>): Promise<void>;
  };
  status(): FieldStatus;
  subscribe(
    listener: (event: { type: "change" } | { type: "status"; value: FieldStatus }) => void,
  ): () => void;
  flush(): Promise<void>;
  close(): Promise<void>;
  visibility(args: {
    targetGroupId: GroupId<S>;
    visible: boolean;
  }): Promise<{ id: GroupId<S>; operationId: OperationId<S> }>;
}

const copy = <T>(value: T): T => structuredClone(value);
function copiedStatus(value: FieldStatus): FieldStatus {
  if (
    !value ||
    !["ready", "closed"].includes(value.lifecycle) ||
    typeof value.dirty !== "boolean" ||
    !Number.isSafeInteger(value.refused) ||
    value.refused < 0
  )
    throw new Error("Invalid field status");
  return {
    lifecycle: value.lifecycle,
    dirty: value.dirty,
    error: value.error === null ? null : cause(value.error),
    refused: value.refused,
  };
}
function copiedToken<S, K>(value: Token | undefined): Identity<S, K> {
  const id = identityOf(value);
  if (id === undefined) throw new Error("Invalid causal identity");
  return Object.freeze({ bytes: id.bytes.slice(0), key: id.key });
}

/**
 * Binds one authorized merge field to read handles and an atomic planned-authoring surface.
 *
 * `group.create` invokes its callback synchronously, records no external effects until it returns,
 * and sends exactly one plan to the backend. Positions authored through the builder are stable
 * relative anchors; asynchronous read-side `position.capture` and `position.locate` remain
 * available for inspection.
 *
 * @returns A field handle whose group receipt has `{ id, result }`, with every returned plan symbol
 * resolved to a copied causal identity.
 * @throws If the field is closed or stale, the callback is asynchronous, the projected result is
 * unsupported, or the backend rejects the atomic plan.
 *
 * @internal
 */
export function bindField<
  S = unknown,
  K extends SupportedKind = SupportedKind,
  RootSetMember = FieldValue<S>,
>(backend: FieldBackend<S>, rootKind: K) {
  if (!kinds.includes(rootKind)) throw new Error("Invalid root container kind");
  let pending: Promise<unknown> | undefined;
  let control: Promise<unknown> | undefined;
  let closing: Promise<void> | undefined;
  let closed = false;
  const epoch = backend.epoch() as Epoch;
  if (typeof epoch !== "bigint" || epoch < 0n || epoch > 0xffffffffffffffffn)
    throw new Error("Invalid field epoch");
  let status = copiedStatus(backend.status());
  const changes = new Set<() => void>();
  const statuses = new Set<(value: FieldStatus) => void>();
  let deferredChange = false;
  const emit = <T>(listeners: Set<(value: T) => void>, value: T) => {
    const snapshot = Array.from(listeners);
    for (const listener of snapshot) {
      try {
        listener(copy(value));
      } catch {}
    }
  };
  const unsubscribe = backend.subscribe((event) => {
    if (closed) return;
    if (event.type === "change") {
      if (pending || control) deferredChange = true;
      else emit(changes, undefined);
    } else {
      status = copiedStatus(event.value);
      if (status.lifecycle === "closed") closed = true;
      emit(statuses, status);
    }
  });
  const flushDeferredChange = () => {
    if (!deferredChange) return;
    getScheduler().wait(0, () => {
      if (closed || !deferredChange || pending || control) return;
      deferredChange = false;
      emit(changes, undefined);
    });
  };
  const ready = (acceptedGroup = false) => {
    if (closed || (closing && !acceptedGroup)) throw new Error("Field is closed");
    if (backend.epoch() !== epoch) throw new Error("staleEpoch");
  };
  // Every read is fenced by the epoch on both sides: a field restored while a read was in flight
  // has no results worth returning.
  const fenced = async <T>(run: () => Promise<T>): Promise<T> => {
    ready();
    const result = await run();
    ready();
    return result;
  };
  const read = <Kind extends ContainerKind, M extends Method<Kind>>(
    address: Address<S, Kind>,
    method: M,
    args: Args<S, Kind, M>,
  ): Promise<Result<S, Kind, M>> => fenced(() => backend.read({ address, method, args }));
  const handles: {
    [Kind in ContainerKind]: (ref: ContainerRef<S, Kind> | null) => ContainerHandle<S, Kind>;
  } = {
    register: (ref) => {
      const value: ContainerHandle<S, "register"> = {
        get: () => read({ kind: "register", ref }, "get", {}),
      };
      return Object.freeze(value);
    },
    count: (ref) => {
      const value: ContainerHandle<S, "count"> = {
        get: () => read({ kind: "count", ref }, "get", {}),
      };
      return Object.freeze(value);
    },
    set: (ref) => {
      const address: Address<S, "set"> = { kind: "set", ref };
      const value: ContainerHandle<S, "set"> = {
        has: (args) => read(address, "has", args),
        list: (args) => read(address, "list", args),
      };
      return Object.freeze(value);
    },
    map: (ref) => {
      const address: Address<S, "map"> = { kind: "map", ref };
      const value: ContainerHandle<S, "map"> = {
        get: (args) => read(address, "get", args),
        list: (args) => read(address, "list", args),
      };
      return Object.freeze(value);
    },
    sequence: (ref) => {
      const address: Address<S, "sequence"> = { kind: "sequence", ref };
      const value: ContainerHandle<S, "sequence"> = {
        get: (args) => read(address, "get", args),
        list: (args) => read(address, "list", args),
        position: {
          capture: (args) => read(address, "position.capture", args),
          locate: (args) => read(address, "position.locate", args),
        },
      };
      return Object.freeze(value);
    },
    tree: (ref) => {
      const address: Address<S, "tree"> = { kind: "tree", ref };
      const value: ContainerHandle<S, "tree"> = {
        get: (args) => read(address, "get", args),
        list: (args) => read(address, "list", args),
        position: {
          capture: (args) => read(address, "position.capture", args),
          locate: (args) => read(address, "position.locate", args),
        },
      };
      return Object.freeze(value);
    },
    text: (ref) => {
      const address: Address<S, "text"> = { kind: "text", ref };
      const value: ContainerHandle<S, "text"> = {
        get: (args) => read(address, "get", args),
        list: (args) => read(address, "list", args),
        position: {
          capture: (args) => read(address, "position.capture", args),
          locate: (args) => read(address, "position.locate", args),
        },
        mark: {
          get: (args) => read(address, "mark.get", args),
          list: (args) => read(address, "mark.list", args),
        },
      };
      return Object.freeze(value);
    },
  };
  const handle = <Kind extends SupportedKind>(
    kind: Kind,
    ref: ContainerRef<S, Kind> | null,
  ): ContainerHandle<S, Kind> => handles[kind](ref);
  const root: Address<S> = { kind: rootKind, ref: null };
  const outsideGroup = () => {
    ready();
    if (pending || control) {
      throw new Error("Operation is not allowed during an ordinary group");
    }
  };
  const runControl = <T>(run: () => Promise<T>): Promise<T> => {
    outsideGroup();
    const result = Promise.resolve()
      .then(run)
      .finally(() => {
        control = undefined;
        flushDeferredChange();
      });
    control = result;
    return result;
  };
  return Object.freeze({
    epoch,
    root: handle(rootKind, null),
    group: Object.freeze({
      visibility: Object.freeze({
        get: ({ id }: { id: GroupId<S> }) => read(root, "visibility.get", { id }),
        async assign({ targetGroupId, visible }: { targetGroupId: GroupId<S>; visible: boolean }) {
          return runControl(async () => {
            if (typeof visible !== "boolean") throw new Error("Visibility must be boolean");
            const result = await backend.visibility({
              targetGroupId: copiedToken(targetGroupId),
              visible,
            });
            return {
              id: copiedToken<S, "group">(result.id),
              operationId: copiedToken<S, "operation">(result.operationId),
            };
          });
        },
      }),
      create<Result extends PlanResult>(
        operations: (
          group: PlanGroup<K, RootSetMember>,
        ) => Result extends PromiseLike<unknown> ? never : Result,
      ): Promise<{ readonly id: GroupId<S>; readonly result: ResolvePlanResult<Result> }> {
        try {
          ready();
        } catch (error) {
          return Promise.reject(error);
        }
        if (pending || control) {
          return Promise.reject(new Error("A group is already in progress"));
        }
        const run = async () => {
          const planner = createPlanGroup<K, RootSetMember>(rootKind);
          const result: unknown = operations(planner.group);
          if (
            result !== null &&
            (typeof result === "object" || typeof result === "function") &&
            typeof (result as { then?: unknown }).then === "function"
          )
            throw new Error("Group callback must be synchronous");
          ready();
          const execution = await backend.execute(planner.plan(result as Result));
          ready(true);
          return Object.freeze({
            id: copiedToken<S, "group">(execution.id),
            result: planner.resolve(result as Result, execution),
          });
        };
        const publication = Promise.resolve()
          .then(run)
          .finally(() => {
            pending = undefined;
            flushDeferredChange();
          });
        pending = publication;
        return publication;
      },
    }),
    container: Object.freeze({
      async get<Kind extends SupportedKind>({
        ref,
      }: {
        ref: ContainerRef<S, Kind>;
      }): Promise<
        { state: "active"; handle: ContainerHandle<S, Kind> } | { state: "dormant" } | null
      > {
        if (!ref || !kinds.includes(ref.kind))
          throw new Error("container.get requires a dynamic ref");
        const captured = { id: copiedToken<S, `container:${Kind}`>(ref.id), kind: ref.kind };
        const dynamic: Address<S> = { kind: ref.kind, ref: captured };
        const state = await read(dynamic, "activity", {});
        return state === null
          ? null
          : state === "dormant"
            ? { state }
            : { state, handle: handle(captured.kind, captured) };
      },
    }),
    change: Object.freeze({
      list: ({ paginationOpts }: { paginationOpts: PaginationOpts }) =>
        fenced(() => backend.changes(paginationOpts)),
      subscribe({ listener }: { listener: () => void }) {
        ready();
        changes.add(listener);
        return () => {
          changes.delete(listener);
        };
      },
    }),
    refusal: Object.freeze({
      get: ({ id }: { id: GroupId<S> }) => fenced(() => backend.refusal.get(copiedToken(id))),
      list: ({ paginationOpts }: { paginationOpts: PaginationOpts }) =>
        fenced(() => backend.refusal.list(paginationOpts)),
      async remove({ id }: { id: GroupId<S> }) {
        await runControl(() => backend.refusal.remove(copiedToken(id)));
      },
    }),
    status: Object.freeze({
      get: (): FieldStatus => copy(status),
      subscribe({ listener }: { listener: (value: FieldStatus) => void }) {
        ready();
        statuses.add(listener);
        emit(new Set([listener]), status);
        return () => {
          statuses.delete(listener);
        };
      },
    }),
    async flush() {
      ready();
      await Promise.all([pending, control]);
      await backend.flush();
    },
    close(): Promise<void> {
      if (closing) return closing;
      closing = (async () => {
        try {
          await Promise.all([pending, control]);
          await backend.flush();
        } finally {
          closed = true;
          unsubscribe();
          try {
            await backend.close();
          } finally {
            status = { ...status, lifecycle: "closed" };
            emit(statuses, status);
            changes.clear();
            statuses.clear();
          }
        }
      })();
      return closing;
    },
  });
}
