import { CONTAINER_KINDS, type ContainerKind } from "./operation";
import { wait } from "../lib/time";
import {
  Cause,
  Identity as WireIdentity,
  type Address,
  type Args,
  type Method,
  type Request,
  type Result,
} from "./wire";
import {
  Plan,
  type PlanCommands,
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
/** A maximal span of consecutive scalars carrying the same marks. @typeParam S The field scope. */
export interface TextRun<S> {
  readonly text: string;
  readonly scalarIds: readonly ScalarId<S>[];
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
  execute(plan: PlanCommands): Promise<PlanExecution>;
  read<K extends ContainerKind, M extends Method<K>>(
    request: Request<S, K, M>,
  ): Promise<Result<S, K, M>>;
  changes(paginationOpts: PaginationOpts): Promise<Page<MaterializedChange<S>>>;
  cursor(): Promise<string>;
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
  if (!value || !["ready", "closed"].includes(value.lifecycle) || typeof value.draft !== "boolean")
    throw new Error("Invalid field status");
  return {
    lifecycle: value.lifecycle,
    draft: value.draft,
    error: value.error === null ? null : Cause.decode(value.error),
  };
}
function copiedToken<S, K>(value: Token | undefined): Identity<S, K> {
  const wire = WireIdentity.encode(value);
  return Object.freeze({ bytes: Uint8Array.from(wire.bytes).buffer, key: wire.key });
}

type Listener<T> = (value: T) => void;

function emit<T>(listeners: Set<Listener<T>>, value: T): void {
  for (const listener of Array.from(listeners)) {
    try {
      listener(copy(value));
    } catch {}
  }
}

/**
 * One authorized merge field: read handles over its root and dynamic containers, and an atomic
 * planned-authoring surface.
 *
 * `author` invokes its callback synchronously, records no external effects until it returns, and
 * sends exactly one plan to the backend. Positions authored through the builder are stable
 * relative anchors; asynchronous read-side `position.capture` remains available for anchoring.
 *
 * @typeParam S The field scope.
 * @typeParam K The root container family.
 * @typeParam RootSetMember The member type a set root admits.
 * @internal
 */
export class Field<
  S = unknown,
  K extends SupportedKind = SupportedKind,
  RootSetMember = FieldValue<S>,
> {
  /** The declared root; a set root admits only the field's declared member type. */
  readonly root: K extends "set" ? SetHandle<S, RootSetMember> : ContainerHandle<S, K>;
  private pending: Promise<unknown> | undefined;
  private control: Promise<unknown> | undefined;
  private closing: Promise<void> | undefined;
  private closed = false;
  private current: FieldStatus;
  private deferredChange = false;
  private readonly changes = new Set<Listener<undefined>>();
  private readonly statuses = new Set<Listener<FieldStatus>>();
  private readonly unsubscribe: () => void;

  constructor(
    private readonly backend: FieldBackend<S>,
    private readonly rootKind: K,
  ) {
    if (!kinds.includes(rootKind)) throw new Error("Invalid root container kind");
    this.current = copiedStatus(backend.status());
    // The set member type is a phantom the wire never checks; this is where the root takes it.
    this.root = this.handle(rootKind, null) as Field<S, K, RootSetMember>["root"];
    this.unsubscribe = backend.subscribe((event) => {
      if (this.closed) return;
      if (event.type === "change") {
        if (this.pending || this.control) this.deferredChange = true;
        else emit(this.changes, undefined);
      } else {
        this.current = copiedStatus(event.value);
        if (this.current.lifecycle === "closed") this.closed = true;
        emit(this.statuses, this.current);
      }
    });
  }

  /**
   * Stages one atomic authored group and sends it as one plan.
   *
   * @returns The group's receipt, `{ id, result }`, with every returned plan symbol resolved to a
   * copied causal identity.
   * @throws If the field is closed, the callback is asynchronous, the projected result is
   * unsupported, or the backend rejects the atomic plan.
   */
  readonly author = <Result extends PlanResult>(
    operations: (
      group: PlanGroup<K, RootSetMember>,
    ) => Result extends PromiseLike<unknown> ? never : Result,
  ): Promise<{ readonly id: GroupId<S>; readonly result: ResolvePlanResult<Result> }> => {
    try {
      this.ready();
    } catch (error) {
      return Promise.reject(error);
    }
    if (this.pending || this.control) {
      return Promise.reject(new Error("A group is already in progress"));
    }
    const run = async () => {
      const plan = new Plan<K, RootSetMember>(this.rootKind);
      const result = operations(plan.group);
      const returned: unknown = result;
      if (
        returned !== null &&
        (typeof returned === "object" || typeof returned === "function") &&
        "then" in returned &&
        typeof returned.then === "function"
      )
        throw new Error("Group callback must be synchronous");
      this.ready();
      const execution = await this.backend.execute(plan.commands(result));
      this.ready(true);
      return Object.freeze({
        id: copiedToken<S, "group">(execution.id),
        result: plan.resolve(result, execution),
      });
    };
    const publication = Promise.resolve()
      .then(run)
      .finally(() => {
        this.pending = undefined;
        this.flushDeferredChange();
      });
    this.pending = publication;
    return publication;
  };

  readonly group = Object.freeze({
    visibility: Object.freeze({
      assign: ({ targetGroupId, visible }: { targetGroupId: GroupId<S>; visible: boolean }) =>
        this.runControl(async () => {
          if (typeof visible !== "boolean") throw new Error("Visibility must be boolean");
          const result = await this.backend.visibility({
            targetGroupId: copiedToken(targetGroupId),
            visible,
          });
          return {
            id: copiedToken<S, "group">(result.id),
            operationId: copiedToken<S, "operation">(result.operationId),
          };
        }),
    }),
  });

  readonly container = Object.freeze({
    get: async <Kind extends SupportedKind>({
      ref,
    }: {
      ref: ContainerRef<S, Kind>;
    }): Promise<
      { state: "active"; handle: ContainerHandle<S, Kind> } | { state: "dormant" } | null
    > => {
      if (!ref || !kinds.includes(ref.kind))
        throw new Error("container.get requires a dynamic ref");
      const captured = { id: copiedToken<S, `container:${Kind}`>(ref.id), kind: ref.kind };
      const dynamic: Address<S> = { kind: ref.kind, ref: captured };
      const state = await this.read(dynamic, "activity", {});
      return state === null
        ? null
        : state === "dormant"
          ? { state }
          : { state, handle: this.handle(captured.kind, captured) };
    },
  });

  readonly change = Object.freeze({
    // The journal opens on a baseline of everything the field holds; a reader that already
    // reads the field whole wants only what changes from here on, and this is where that starts.
    capture: async () => {
      this.ready();
      return await this.backend.cursor();
    },
    list: async ({ paginationOpts }: { paginationOpts: PaginationOpts }) => {
      this.ready();
      return await this.backend.changes(paginationOpts);
    },
    subscribe: ({ listener }: { listener: () => void }) => {
      this.ready();
      this.changes.add(listener);
      return () => {
        this.changes.delete(listener);
      };
    },
  });

  readonly status = Object.freeze({
    get: (): FieldStatus => copy(this.current),
    subscribe: ({ listener }: { listener: (value: FieldStatus) => void }) => {
      this.ready();
      this.statuses.add(listener);
      emit(new Set([listener]), this.current);
      return () => {
        this.statuses.delete(listener);
      };
    },
  });

  readonly flush = async (): Promise<void> => {
    this.ready();
    await Promise.all([this.pending, this.control]);
    await this.backend.flush();
  };

  readonly close = (): Promise<void> => {
    this.closing ??= (async () => {
      try {
        await Promise.all([this.pending, this.control]);
        await this.backend.flush();
      } finally {
        this.closed = true;
        this.unsubscribe();
        try {
          await this.backend.close();
        } finally {
          this.current = { ...this.current, lifecycle: "closed" };
          emit(this.statuses, this.current);
          this.changes.clear();
          this.statuses.clear();
        }
      }
    })();
    return this.closing;
  };

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  private ready(acceptedGroup = false): void {
    if (this.closed || (this.closing && !acceptedGroup)) throw new Error("Field is closed");
  }

  private flushDeferredChange(): void {
    if (!this.deferredChange) return;
    wait(0, () => {
      if (this.closed || !this.deferredChange || this.pending || this.control) return;
      this.deferredChange = false;
      emit(this.changes, undefined);
    });
  }

  private runControl<T>(run: () => Promise<T>): Promise<T> {
    this.ready();
    if (this.pending || this.control) {
      throw new Error("Operation is not allowed during an ordinary group");
    }
    const result = Promise.resolve()
      .then(run)
      .finally(() => {
        this.control = undefined;
        this.flushDeferredChange();
      });
    this.control = result;
    return result;
  }

  private async read<Kind extends ContainerKind, M extends Method<Kind>>(
    address: Address<S, Kind>,
    method: M,
    args: Args<S, Kind, M>,
  ): Promise<Result<S, Kind, M>> {
    this.ready();
    return await this.backend.read({ address, method, args });
  }

  private handle<Kind extends SupportedKind>(
    kind: Kind,
    ref: ContainerRef<S, Kind> | null,
  ): ContainerHandle<S, Kind> {
    const handles: {
      [Kind in ContainerKind]: (ref: ContainerRef<S, Kind> | null) => ContainerHandle<S, Kind>;
    } = {
      register: (ref) => {
        const value: ContainerHandle<S, "register"> = {
          get: () => this.read({ kind: "register", ref }, "get", {}),
        };
        return Object.freeze(value);
      },
      count: (ref) => {
        const value: ContainerHandle<S, "count"> = {
          get: () => this.read({ kind: "count", ref }, "get", {}),
        };
        return Object.freeze(value);
      },
      set: (ref) => {
        const address: Address<S, "set"> = { kind: "set", ref };
        const value: ContainerHandle<S, "set"> = {
          has: (args) => this.read(address, "has", args),
          list: (args) => this.read(address, "list", args),
        };
        return Object.freeze(value);
      },
      map: (ref) => {
        const address: Address<S, "map"> = { kind: "map", ref };
        const value: ContainerHandle<S, "map"> = {
          get: (args) => this.read(address, "get", args),
          list: (args) => this.read(address, "list", args),
        };
        return Object.freeze(value);
      },
      sequence: (ref) => {
        const address: Address<S, "sequence"> = { kind: "sequence", ref };
        const value: ContainerHandle<S, "sequence"> = {
          get: (args) => this.read(address, "get", args),
          list: (args) => this.read(address, "list", args),
          position: {
            capture: (args) => this.read(address, "position.capture", args),
          },
        };
        return Object.freeze(value);
      },
      tree: (ref) => {
        const address: Address<S, "tree"> = { kind: "tree", ref };
        const value: ContainerHandle<S, "tree"> = {
          get: (args) => this.read(address, "get", args),
          list: (args) => this.read(address, "list", args),
          position: {
            capture: (args) => this.read(address, "position.capture", args),
          },
        };
        return Object.freeze(value);
      },
      text: (ref) => {
        const address: Address<S, "text"> = { kind: "text", ref };
        const value: ContainerHandle<S, "text"> = {
          get: (args) => this.read(address, "get", args),
          list: (args) => this.read(address, "list", args),
          position: {
            capture: (args) => this.read(address, "position.capture", args),
          },
          mark: {
            list: (args) => this.read(address, "mark.list", args),
          },
        };
        return Object.freeze(value);
      },
    };
    return handles[kind](ref);
  }
}
