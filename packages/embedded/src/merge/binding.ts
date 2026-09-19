import { CONTAINER_KINDS, type ContainerKind } from "./operation";
import { encodeBindingResult } from "./binding-result";
import { getScheduler } from "../lib/time";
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
type MarkAffinity = { start: "fixed" | "expand"; end: "fixed" | "expand" };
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
type Address = { kind: SupportedKind; ref: ContainerRef<unknown> | null };
type Request = { address: Address; method: string; args: Record<string, unknown> };
/** @internal */
export interface FieldBackend {
  epoch(): bigint;
  execute(plan: Plan): Promise<PlanExecution>;
  read(request: Request): Promise<unknown>;
  container(ref: ContainerRef<unknown>): Promise<"active" | "dormant" | null>;
  status(): FieldStatus;
  subscribe(
    listener: (event: { type: "change" } | { type: "status"; value: FieldStatus }) => void,
  ): () => void;
  flush(): Promise<void>;
  close(): Promise<void>;
  visibility(args: {
    targetGroupId: Token;
    visible: boolean;
  }): Promise<{ id: Token; operationId: Token }>;
  removeRefusal(args: { id: Token }): Promise<void>;
}

const copy = <T>(value: T): T => structuredClone(value);
function freezeRead<T>(value: T): T {
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return value;
  if (Array.isArray(value)) {
    for (const item of value) freezeRead(item);
  } else {
    for (const item of Object.values(value)) freezeRead(item);
  }
  return Object.freeze(value);
}
function copiedCause(value: NonNullable<FieldStatus["error"]>): NonNullable<FieldStatus["error"]> {
  if (
    !value ||
    typeof value.message !== "string" ||
    (value.code !== undefined && typeof value.code !== "string")
  )
    throw new Error("Invalid reporting cause");
  return {
    message: Array.from(value.message).slice(0, 512).join(""),
    ...(value.code === undefined ? {} : { code: value.code }),
  };
}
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
    error: value.error === null ? null : copiedCause(value.error),
    refused: value.refused,
  };
}
function copiedRefusal<S>(value: Refusal<S>): Refusal<S> {
  if (
    ![
      "identityConflict",
      "staleEpoch",
      "limitExceeded",
      "dependencyRejected",
      "dependencyExcluded",
      "invalidGroup",
      "bundleRejected",
    ].includes(value.code)
  )
    throw new Error("Invalid refusal disposition");
  return {
    id: copiedToken<S, "group">(value.id),
    code: value.code,
    cause: copiedCause(value.cause),
  };
}
function copiedToken<S, K>(value: Token | undefined): Identity<S, K> {
  if (!value || !(value.bytes instanceof ArrayBuffer) || typeof value.key !== "string")
    throw new Error("Invalid causal identity");
  return Object.freeze({ bytes: value.bytes.slice(0), key: value.key });
}
function pagination(value: unknown): asserts value is PaginationOpts {
  const page = value as PaginationOpts;
  if (
    !page ||
    !Number.isSafeInteger(page.numItems) ||
    page.numItems < 1 ||
    page.numItems > 64 ||
    (page.cursor !== null &&
      (typeof page.cursor !== "string" || new TextEncoder().encode(page.cursor).length > 256))
  )
    throw new Error("Invalid paginationOpts");
}
function argumentsCheck(method: string, args: Record<string, unknown>) {
  if (method.endsWith("list")) pagination(args.paginationOpts);
  if (
    method === "position.capture" &&
    (typeof args.index !== "bigint" ||
      args.index < 0n ||
      args.index > 0xffff_ffff_ffff_ffffn ||
      (args.affinity !== "left" && args.affinity !== "right"))
  )
    throw new Error("Position requires a bigint gap and explicit affinity");
  if ("delta" in args && typeof args.delta !== "bigint")
    throw new Error("Count delta must be bigint");
  if (method.startsWith("mark.") && (method.endsWith("assign") || method.endsWith("retract"))) {
    const affinity = args.affinity as MarkAffinity;
    if (
      !affinity ||
      !["fixed", "expand"].includes(affinity.start) ||
      !["fixed", "expand"].includes(affinity.end)
    )
      throw new Error("Text marks require explicit boundary affinity");
  }
  if ("scalarIds" in args) {
    const scalars = args.scalarIds as ScalarSelector<unknown>[];
    if (!Array.isArray(scalars) || scalars.length === 0 || scalars.length > 4096)
      throw new Error("Invalid scalar selection");
    for (const scalar of scalars) {
      copiedToken(scalar.operationId);
      if (
        !Number.isSafeInteger(scalar.scalarOffset) ||
        scalar.scalarOffset < 0 ||
        scalar.scalarOffset > 32767
      )
        throw new Error("Invalid scalar offset");
    }
  }
  for (const name of ["id", "nodeId", "elementId", "parentNodeId", "position", "targetGroupId"])
    if (args[name] !== undefined && args[name] !== null) copiedToken(args[name] as Token);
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
  V extends FieldValue<S> = FieldValue<S>,
  RootSetMember = V,
>(backend: FieldBackend, rootKind: K) {
  if (!kinds.includes(rootKind)) throw new Error("Invalid root container kind");
  let pending: Promise<unknown> | undefined;
  let control: Promise<unknown> | undefined;
  let controlActive = false;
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
      if (pending || controlActive) deferredChange = true;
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
      if (closed || !deferredChange || pending || controlActive) return;
      deferredChange = false;
      emit(changes, undefined);
    });
  };
  const ready = (acceptedGroup = false) => {
    if (closed || (closing && !acceptedGroup)) throw new Error("Field is closed");
    if (backend.epoch() !== epoch) throw new Error("staleEpoch");
  };
  const read = async <T>(
    address: Address,
    method: string,
    args: Record<string, unknown>,
  ): Promise<T> => {
    ready();
    argumentsCheck(method, args);
    let result = copy(await backend.read({ address: copy(address), method, args: copy(args) }));
    ready();
    if (method === "position.capture") result = copiedToken(result as Token);
    if (method === "position.locate") {
      const index = address.kind === "tree" ? (result as { index: unknown }).index : result;
      if (typeof index !== "bigint" || index < 0n) throw new Error("Invalid located position");
      if (address.kind === "tree") {
        const located = result as { parentNodeId: Token | null; index: bigint };
        result = {
          index: located.index,
          parentNodeId: located.parentNodeId === null ? null : copiedToken(located.parentNodeId),
        };
      }
    }
    if (method === "visibility.get" && result !== null) {
      const visibility = result as { id: Token; visible: boolean };
      if (typeof visibility.visible !== "boolean") throw new Error("Invalid group visibility");
      result = { id: copiedToken(visibility.id), visible: visibility.visible };
    }
    if (method === "refusal.get" && result !== null) result = copiedRefusal(result as Refusal<S>);
    if (method === "refusal.list") {
      const page = result as Page<Refusal<S>>;
      if (Array.isArray(page?.page))
        result = {
          page: page.page.map(copiedRefusal),
          isDone: page.isDone,
          continueCursor: page.continueCursor,
        };
    }
    if (method.endsWith("list")) {
      const page = result as Page<unknown>;
      const options = args.paginationOpts as PaginationOpts;
      if (
        !page ||
        !Array.isArray(page.page) ||
        page.page.length > options.numItems ||
        typeof page.isDone !== "boolean" ||
        typeof page.continueCursor !== "string" ||
        new TextEncoder().encode(page.continueCursor).length > 256
      )
        throw new Error("Backend returned an invalid bounded page");
      if (
        address.kind === "text" &&
        method === "list" &&
        (page.page as { scalarIds: unknown[] }[]).reduce(
          (total, run) => total + run.scalarIds.length,
          0,
        ) > options.numItems
      )
        throw new Error("Backend returned too many text scalars");
      let bytes = 0;
      for (const item of page.page) {
        bytes += encodeBindingResult(address.kind, method, item).byteLength;
        if (bytes > 262144) throw new Error("Backend page exceeds encoded-result limit");
      }
      if (!page.isDone && (page.page.length === 0 || page.continueCursor.length === 0))
        throw new Error("Backend returned a non-progressing page");
    } else if (
      result !== null &&
      method !== "position.capture" &&
      method !== "position.locate" &&
      method !== "visibility.get"
    ) {
      if (encodeBindingResult(address.kind, method, result).byteLength > 262144)
        throw new Error("Backend read exceeds encoded-result limit");
    }
    return freezeRead(result as T);
  };
  const handle = <Kind extends SupportedKind>(
    kind: Kind,
    ref: ContainerRef<unknown> | null,
  ): ContainerHandle<S, Kind, V> => {
    const address = { kind, ref: copy(ref) };
    const get = (args: Record<string, unknown> = {}) => read(address, "get", args);
    const list = (args: Record<string, unknown>) => read(address, "list", args);
    const position = {
      capture: (args: Record<string, unknown>) => read(address, "position.capture", args),
      locate: (args: Record<string, unknown>) => read(address, "position.locate", args),
    };
    const value =
      kind === "register"
        ? { get }
        : kind === "set"
          ? {
              has: (args: Record<string, unknown>) => read(address, "has", args),
              list,
            }
          : kind === "sequence"
            ? {
                get,
                list,
                position,
              }
            : kind === "map"
              ? { get, list }
              : kind === "count"
                ? { get }
                : kind === "tree"
                  ? {
                      get,
                      list,
                      position,
                    }
                  : {
                      get,
                      list,
                      position,
                      mark: {
                        get: (args: Record<string, unknown>) => read(address, "mark.get", args),
                        list: (args: Record<string, unknown>) => read(address, "mark.list", args),
                      },
                    };
    return Object.freeze(value) as unknown as ContainerHandle<S, Kind, V>;
  };
  const root = handle(rootKind, null);
  const outsideGroup = () => {
    ready();
    if (pending || controlActive) {
      throw new Error("Operation is not allowed during an ordinary group");
    }
  };
  const runControl = <T>(run: () => Promise<T>): Promise<T> => {
    outsideGroup();
    controlActive = true;
    const result = Promise.resolve()
      .then(run)
      .finally(() => {
        controlActive = false;
        control = undefined;
        flushDeferredChange();
      });
    control = result;
    return result;
  };
  return Object.freeze({
    epoch,
    root,
    group: Object.freeze({
      visibility: Object.freeze({
        get: ({ id }: { id: GroupId<S> }) =>
          read<{ id: GroupId<S>; visible: boolean } | null>(
            { kind: rootKind, ref: null },
            "visibility.get",
            { id },
          ),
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
        if (pending || controlActive) {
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
        { state: "active"; handle: ContainerHandle<S, Kind, V> } | { state: "dormant" } | null
      > {
        ready();
        if (!ref || !kinds.includes(ref.kind))
          throw new Error("container.get requires a dynamic ref");
        const captured = { id: copiedToken<S, `container:${Kind}`>(ref.id), kind: ref.kind };
        const state = await backend.container(copy(captured));
        ready();
        return state === null
          ? null
          : state === "dormant"
            ? { state }
            : { state, handle: handle(captured.kind, captured) };
      },
    }),
    change: Object.freeze({
      list: ({ paginationOpts }: { paginationOpts: PaginationOpts }) =>
        read<Page<MaterializedChange<S>>>({ kind: rootKind, ref: null }, "change.list", {
          paginationOpts,
        }),
      subscribe({ listener }: { listener: () => void }) {
        ready();
        changes.add(listener);
        return () => {
          changes.delete(listener);
        };
      },
    }),
    refusal: Object.freeze({
      get: ({ id }: { id: GroupId<S> }) =>
        read<Refusal<S> | null>({ kind: rootKind, ref: null }, "refusal.get", { id }),
      list: ({ paginationOpts }: { paginationOpts: PaginationOpts }) =>
        read<Page<Refusal<S>>>({ kind: rootKind, ref: null }, "refusal.list", { paginationOpts }),
      async remove({ id }: { id: GroupId<S> }) {
        await runControl(() => backend.removeRefusal({ id: copiedToken(id) }));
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
