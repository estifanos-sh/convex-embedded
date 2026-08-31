const SCOPE: unique symbol = Symbol("scope");
const AUTHOR: unique symbol = Symbol("author");
const HANDLE: unique symbol = Symbol("handle");
const REFERENCE: unique symbol = Symbol("reference");
const IDENTITY: unique symbol = Symbol("identity");

export type ContainerKind = "register" | "count" | "set" | "map" | "sequence" | "text" | "tree";

export type TestScope<Name extends string> = Readonly<{ [SCOPE]: Name }>;
type Identity<Name extends string, Scope> = string & { readonly [IDENTITY]: [Name, Scope] };

export type Epoch = string & { readonly [IDENTITY]: "epoch" };
export type GroupId<Scope> = Identity<"group", Scope>;
export type OperationId<Scope> = Identity<"operation", Scope>;
export type ContainerId<Scope, Kind extends ContainerKind> = Identity<`container:${Kind}`, Scope>;
export type ElementId<Scope> = Identity<"element", Scope>;
export type NodeId<Scope> = Identity<"node", Scope>;
export type PositionId<Scope, Kind extends "sequence" | "tree"> = Identity<
  `position:${Kind}`,
  Scope
>;
export type ScalarId<Scope> = Readonly<{
  operationId: OperationId<Scope>;
  scalarOffset: number;
}>;

export interface ContainerRef<Scope, Kind extends ContainerKind> {
  readonly id: ContainerId<Scope, Kind>;
  readonly kind: Kind;
  readonly [REFERENCE]: Readonly<{ scope: Scope; kind: Kind }>;
}

export type AnyContainerRef<Scope> = {
  [Kind in ContainerKind]: ContainerRef<Scope, Kind>;
}[ContainerKind];

export type CrdtValue<Scope> =
  | null
  | boolean
  | string
  | bigint
  | number
  | ArrayBuffer
  | AnyContainerRef<Scope>
  | readonly CrdtValue<Scope>[]
  | Readonly<{ [key: string]: CrdtValue<Scope> }>;

export interface PaginationOpts {
  readonly numItems: number;
  readonly cursor: string | null;
}

export const TEST_MAX_PAGE_ITEMS = 64;
const TEST_MAX_CURSOR_BYTES = 256;
const CONTAINER_KINDS = new Set<ContainerKind>([
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
]);

export interface Page<Item> {
  readonly page: readonly Item[];
  readonly isDone: boolean;
  readonly continueCursor: string;
}

export interface SequencePosition<Scope> {
  readonly afterPositionId: PositionId<Scope, "sequence"> | null;
}

export interface TextPosition<Scope> {
  readonly afterScalarId: ScalarId<Scope> | null;
}

export interface TreePosition<Scope> {
  readonly parentNodeId: NodeId<Scope> | null;
  readonly afterPositionId: PositionId<Scope, "tree"> | null;
}

export interface OperationResult<Scope> {
  readonly id: OperationId<Scope>;
}

export interface SequenceInsertResult<Scope> {
  readonly id: ElementId<Scope>;
  readonly operationId: OperationId<Scope>;
  readonly positionId: PositionId<Scope, "sequence">;
}

export interface PositionResult<Scope, Kind extends "sequence" | "tree"> {
  readonly id: PositionId<Scope, Kind>;
  readonly operationId: OperationId<Scope>;
}

export interface TextInsertResult<Scope> {
  readonly id: OperationId<Scope>;
  readonly scalarCount: number;
}

export interface TreeInsertResult<Scope> {
  readonly id: NodeId<Scope>;
  readonly operationId: OperationId<Scope>;
  readonly positionId: PositionId<Scope, "tree">;
}

export interface GroupAuthor<Scope> {
  readonly [AUTHOR]: Scope;
}

interface HandleBrand<Scope, Kind extends ContainerKind> {
  readonly [HANDLE]: Readonly<{ scope: Scope; kind: Kind }>;
}

export interface RegisterHandle<Scope, Value extends CrdtValue<Scope>> extends HandleBrand<
  Scope,
  "register"
> {
  assign(args: { group: GroupAuthor<Scope>; value: Value }): OperationResult<Scope>;
  readonly read: {
    get(): Promise<Readonly<{ operationId: OperationId<Scope>; value: Value }> | null>;
  };
}

export interface CountHandle<Scope> extends HandleBrand<Scope, "count"> {
  add(args: { group: GroupAuthor<Scope>; delta: bigint }): OperationResult<Scope>;
  readonly read: { get(): Promise<bigint> };
}

export interface SetHandle<Scope, Value extends CrdtValue<Scope>> extends HandleBrand<
  Scope,
  "set"
> {
  add(args: { group: GroupAuthor<Scope>; value: Value }): OperationResult<Scope>;
  retract(args: { group: GroupAuthor<Scope>; value: Value }): OperationResult<Scope>;
  readonly read: {
    has(args: { value: Value }): Promise<boolean>;
    list(args: { paginationOpts: PaginationOpts }): Promise<Page<Value>>;
  };
}

export interface MapHandle<Scope, Value extends CrdtValue<Scope>> extends HandleBrand<
  Scope,
  "map"
> {
  assign(args: { group: GroupAuthor<Scope>; key: string; value: Value }): OperationResult<Scope>;
  retract(args: { group: GroupAuthor<Scope>; key: string }): OperationResult<Scope>;
  readonly read: {
    get(args: { key: string }): Promise<Readonly<{
      key: string;
      operationId: OperationId<Scope>;
      value: Value;
    }> | null>;
    list(args: { paginationOpts: PaginationOpts }): Promise<
      Page<
        Readonly<{
          key: string;
          operationId: OperationId<Scope>;
          value: Value;
        }>
      >
    >;
  };
}

export interface SequenceHandle<Scope, Value extends CrdtValue<Scope>> extends HandleBrand<
  Scope,
  "sequence"
> {
  insert(args: {
    group: GroupAuthor<Scope>;
    position: SequencePosition<Scope>;
    value: Value;
  }): SequenceInsertResult<Scope>;
  move(args: {
    group: GroupAuthor<Scope>;
    elementId: ElementId<Scope>;
    position: SequencePosition<Scope>;
  }): PositionResult<Scope, "sequence">;
  retract(args: { group: GroupAuthor<Scope>; elementId: ElementId<Scope> }): OperationResult<Scope>;
  readonly read: {
    get(args: { id: ElementId<Scope> }): Promise<Readonly<{
      id: ElementId<Scope>;
      positionId: PositionId<Scope, "sequence">;
      value: Value;
    }> | null>;
    list(args: { paginationOpts: PaginationOpts }): Promise<
      Page<
        Readonly<{
          id: ElementId<Scope>;
          positionId: PositionId<Scope, "sequence">;
          value: Value;
        }>
      >
    >;
  };
  readonly position: {
    capture(args: { index: number }): Promise<SequencePosition<Scope>>;
    locate(args: { position: SequencePosition<Scope> }): Promise<number>;
  };
}

export interface TextHandle<Scope> extends HandleBrand<Scope, "text"> {
  insert(args: {
    group: GroupAuthor<Scope>;
    position: TextPosition<Scope>;
    text: string;
  }): TextInsertResult<Scope>;
  retract(args: {
    group: GroupAuthor<Scope>;
    scalarIds: readonly ScalarId<Scope>[];
  }): OperationResult<Scope>;
  readonly mark: {
    assign(args: {
      group: GroupAuthor<Scope>;
      scalarIds: readonly ScalarId<Scope>[];
      key: string;
      value: CrdtValue<Scope>;
    }): OperationResult<Scope>;
    retract(args: {
      group: GroupAuthor<Scope>;
      scalarIds: readonly ScalarId<Scope>[];
      key: string;
    }): OperationResult<Scope>;
  };
  readonly read: {
    get(args: {
      id: ScalarId<Scope>;
    }): Promise<Readonly<{ id: ScalarId<Scope>; value: string }> | null>;
    list(args: { paginationOpts: PaginationOpts }): Promise<
      Page<
        Readonly<{
          text: string;
          scalarIds: readonly ScalarId<Scope>[];
        }>
      >
    >;
    readonly mark: {
      get(args: { scalarId: ScalarId<Scope>; key: string }): Promise<Readonly<{
        key: string;
        operationId: OperationId<Scope>;
        value: CrdtValue<Scope>;
      }> | null>;
      list(args: { scalarId: ScalarId<Scope>; paginationOpts: PaginationOpts }): Promise<
        Page<
          Readonly<{
            key: string;
            operationId: OperationId<Scope>;
            value: CrdtValue<Scope>;
          }>
        >
      >;
    };
  };
  readonly position: {
    capture(args: { index: number }): Promise<TextPosition<Scope>>;
    locate(args: { position: TextPosition<Scope> }): Promise<number>;
  };
}

export interface TreeHandle<Scope, Value extends CrdtValue<Scope>> extends HandleBrand<
  Scope,
  "tree"
> {
  insert(args: {
    group: GroupAuthor<Scope>;
    position: TreePosition<Scope>;
    value: Value;
  }): TreeInsertResult<Scope>;
  move(args: {
    group: GroupAuthor<Scope>;
    nodeId: NodeId<Scope>;
    position: TreePosition<Scope>;
  }): PositionResult<Scope, "tree">;
  retract(args: { group: GroupAuthor<Scope>; nodeId: NodeId<Scope> }): OperationResult<Scope>;
  readonly read: {
    get(args: { id: NodeId<Scope> }): Promise<Readonly<{
      id: NodeId<Scope>;
      parentNodeId: NodeId<Scope> | null;
      positionId: PositionId<Scope, "tree">;
      value: Value;
    }> | null>;
    list(args: { parentNodeId: NodeId<Scope> | null; paginationOpts: PaginationOpts }): Promise<
      Page<
        Readonly<{
          id: NodeId<Scope>;
          parentNodeId: NodeId<Scope> | null;
          positionId: PositionId<Scope, "tree">;
          value: Value;
        }>
      >
    >;
  };
  readonly position: {
    capture(args: {
      parentNodeId: NodeId<Scope> | null;
      index: number;
    }): Promise<TreePosition<Scope>>;
    locate(args: { position: TreePosition<Scope> }): Promise<
      Readonly<{
        parentNodeId: NodeId<Scope> | null;
        index: number;
      }>
    >;
  };
}

export type ContainerHandleFor<
  Scope,
  Kind extends ContainerKind,
  Value extends CrdtValue<Scope> = CrdtValue<Scope>,
> = Kind extends "register"
  ? RegisterHandle<Scope, Value>
  : Kind extends "count"
    ? CountHandle<Scope>
    : Kind extends "set"
      ? SetHandle<Scope, Value>
      : Kind extends "map"
        ? MapHandle<Scope, Value>
        : Kind extends "sequence"
          ? SequenceHandle<Scope, Value>
          : Kind extends "text"
            ? TextHandle<Scope>
            : TreeHandle<Scope, Value>;

export interface ContainerCreateResult<Scope, Kind extends ContainerKind> {
  readonly id: ContainerId<Scope, Kind>;
  readonly operationId: OperationId<Scope>;
  readonly ref: ContainerRef<Scope, Kind>;
  readonly handle: ContainerHandleFor<Scope, Kind>;
}

export type ContainerGetResult<Scope, Kind extends ContainerKind> =
  | Readonly<{ state: "active"; handle: ContainerHandleFor<Scope, Kind> }>
  | Readonly<{ state: "dormant" }>
  | null;

export interface GroupVisibility<Scope> {
  readonly id: GroupId<Scope>;
  readonly visible: boolean;
}

export interface FieldStatus {
  readonly lifecycle: "ready" | "closed";
  readonly dirty: boolean;
  readonly error: Readonly<{ code?: string; message: string }> | null;
  readonly refused: number;
}

export interface Cause {
  readonly code?: string;
  readonly message: string;
}

export interface Refusal<Scope> {
  readonly id: GroupId<Scope>;
  readonly cause: Cause;
}

export interface RefusalSurface<Scope> {
  get(args: { id: GroupId<Scope> }): Promise<Refusal<Scope> | null>;
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<Refusal<Scope>>>;
  remove(args: { id: GroupId<Scope> }): Promise<void>;
}

export interface TestRefusalInput<Scope> extends Refusal<Scope> {
  readonly dependsOn: readonly GroupId<Scope>[];
}

export interface TestField<
  Scope,
  RootKind extends ContainerKind,
  RootValue extends CrdtValue<Scope> = CrdtValue<Scope>,
> {
  readonly epoch: Epoch;
  readonly root: ContainerHandleFor<Scope, RootKind, RootValue>;
  readonly group: {
    create<Result>(args: {
      operations: (
        group: GroupAuthor<Scope>,
      ) => Result extends PromiseLike<unknown> ? never : Result;
    }): Promise<Readonly<{ id: GroupId<Scope>; result: Result }>>;
    readonly visibility: {
      get(args: { id: GroupId<Scope> }): Promise<GroupVisibility<Scope> | null>;
      assign(args: { targetGroupId: GroupId<Scope>; visible: boolean }): Promise<
        Readonly<{
          id: GroupId<Scope>;
          operationId: OperationId<Scope>;
        }>
      >;
    };
  };
  readonly container: {
    create<Kind extends ContainerKind>(args: {
      group: GroupAuthor<Scope>;
      kind: Kind;
    }): ContainerCreateResult<Scope, Kind>;
    get<Kind extends ContainerKind>(args: {
      ref: ContainerRef<Scope, Kind>;
    }): Promise<ContainerGetResult<Scope, Kind>>;
  };
  subscribe(args: { listener: () => void }): () => void;
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly status: {
    get(): FieldStatus;
    subscribe(args: { listener: (status: FieldStatus) => void }): () => void;
  };
  readonly refusal: RefusalSurface<Scope>;
}

type Staged = {
  author: GroupAuthor<unknown>;
  operations: number;
  created: Map<object, { publications: number; kind: ContainerKind; ref: object; handle: object }>;
  poisoned: Error | null;
  active: boolean;
};

const AUTHOR_STAGES = new WeakMap<object, Staged>();
let NEXT_CURSOR_TOKEN = 1;
let NEXT_RUNTIME_SCOPE = 1;
const GLOBAL_IDENTITIES = new Map<string, Readonly<{ runtimeScope: string; name: string }>>();

type TestRecoveryControl<Scope> = {
  set(args: {
    dirty: boolean;
    error: Cause | null;
    refusals: readonly TestRefusalInput<Scope>[];
  }): void;
};

const TEST_RECOVERY_CONTROLS = new WeakMap<object, TestRecoveryControl<unknown>>();

/** Test-only recovery injection. It is not a candidate field method or package export. */
export function setTestRecoveryState<
  Scope,
  Kind extends ContainerKind,
  Value extends CrdtValue<Scope>,
>(
  field: TestField<Scope, Kind, Value>,
  args: {
    dirty: boolean;
    error: Cause | null;
    refusals: readonly TestRefusalInput<Scope>[];
  },
): void {
  const control = TEST_RECOVERY_CONTROLS.get(field) as TestRecoveryControl<Scope> | undefined;
  if (control === undefined) throw new TypeError("unknown test field");
  control.set(args);
}

function validatePagination(paginationOpts: PaginationOpts): void {
  if (
    !Number.isSafeInteger(paginationOpts.numItems) ||
    paginationOpts.numItems <= 0 ||
    paginationOpts.numItems > TEST_MAX_PAGE_ITEMS
  ) {
    throw new TypeError(
      `paginationOpts.numItems must be a positive safe integer at most ${TEST_MAX_PAGE_ITEMS}`,
    );
  }
  if (
    paginationOpts.cursor !== null &&
    new TextEncoder().encode(paginationOpts.cursor).byteLength > TEST_MAX_CURSOR_BYTES
  ) {
    throw new TypeError(
      `paginationOpts.cursor must be at most ${TEST_MAX_CURSOR_BYTES} UTF-8 bytes`,
    );
  }
}

function compareUtf8(left: string, right: string): number {
  const leftBytes = new TextEncoder().encode(left);
  const rightBytes = new TextEncoder().encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    if (leftBytes[index] !== rightBytes[index]) return leftBytes[index]! - rightBytes[index]!;
  }
  return leftBytes.length - rightBytes.length;
}

function normalizeCause(cause: Cause): Cause {
  const message = Array.from(cause.message).slice(0, 512).join("");
  return Object.freeze(cause.code === undefined ? { message } : { code: cause.code, message });
}

function safeIndex(index: number): void {
  if (!Number.isSafeInteger(index) || index < 0) {
    throw new TypeError("index must be a non-negative safe integer");
  }
  if (index !== 0) throw new RangeError("the shape subject materializes only the empty view");
}

function visitRefs(value: unknown, visit: (ref: object) => void): void {
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return;
  if (REFERENCE in value) {
    visit(value);
    return;
  }
  if (Array.isArray(value)) {
    for (const item of value) visitRefs(item, visit);
    return;
  }
  for (const item of Object.values(value)) visitRefs(item, visit);
}

function isThenable(value: unknown): value is PromiseLike<unknown> {
  return (
    (typeof value === "object" || typeof value === "function") &&
    value !== null &&
    "then" in value &&
    typeof value.then === "function"
  );
}

/** A non-semantic runtime shape subject. It records no merge state. */
export function createTestField<
  const Name extends string,
  const RootKind extends ContainerKind,
  RootValue extends CrdtValue<TestScope<Name>> = CrdtValue<TestScope<Name>>,
>(args: { scope: Name; rootKind: RootKind }): TestField<TestScope<Name>, RootKind, RootValue> {
  type Scope = TestScope<Name>;
  const scope = Object.freeze({ [SCOPE]: args.scope }) as Scope;
  const runtimeScope = `${args.scope}:${NEXT_RUNTIME_SCOPE++}`;
  const groups = new Map<string, boolean>();
  const containers = new Map<object, { state: "active" | "dormant"; handle: object }>();
  const mintedRefs = new WeakMap<object, ContainerKind>();
  const listeners = new Set<() => void>();
  const statusListeners = new Set<(status: FieldStatus) => void>();
  let staged: Staged | null = null;
  let next = 1;
  let cursorVersion = 0;
  let status: FieldStatus = Object.freeze({
    lifecycle: "ready",
    dirty: false,
    error: null,
    refused: 0,
  });
  const cursors = new Map<string, Readonly<{ readKey: string; version: number; offset: number }>>();
  const refusals = new Map<
    GroupId<Scope>,
    Readonly<{ refusal: Refusal<Scope>; dependsOn: readonly GroupId<Scope>[] }>
  >();
  const identityMeta = new Map<
    string,
    { names: Set<string>; containerKey: string | null; scalarCount?: number }
  >();

  const ensureOpen = (): void => {
    if (status.lifecycle === "closed") throw new TypeError("field handle is closed");
  };

  const ensureAuthorable = (): void => {
    ensureOpen();
    if (status.refused !== 0) {
      throw new TypeError("field has retained refusals; remove them before authoring");
    }
  };

  const notifyInvalidation = (): void => {
    cursorVersion += 1;
    for (const listener of listeners) {
      try {
        listener();
      } catch {
        // Listener failures never change an already accepted operation's settlement.
      }
    }
  };

  const notifyStatus = (): void => {
    for (const listener of statusListeners) {
      try {
        listener(status);
      } catch {
        // Status observers cannot interrupt lifecycle or recovery transitions.
      }
    }
  };

  const readPage = <Item>(
    readKey: string,
    items: readonly Item[],
    paginationOpts: PaginationOpts,
  ): Page<Item> => {
    ensureOpen();
    validatePagination(paginationOpts);
    let offset = 0;
    let version = cursorVersion;
    if (paginationOpts.cursor !== null) {
      const cursor = cursors.get(paginationOpts.cursor);
      if (cursor === undefined || cursor.readKey !== readKey) {
        throw new TypeError(
          "pagination cursor belongs to another field, container, read, or selector",
        );
      }
      if (cursor.version !== cursorVersion) {
        throw new TypeError("pagination cursor snapshot is stale");
      }
      offset = cursor.offset;
      version = cursor.version;
    }
    const page = items.slice(offset, offset + paginationOpts.numItems);
    const followingOffset = offset + page.length;
    const isDone = followingOffset >= items.length;
    if (isDone) return { page, isDone: true, continueCursor: "" };
    const continueCursor = `cursor:${NEXT_CURSOR_TOKEN++}`;
    cursors.set(continueCursor, { readKey, version, offset: followingOffset });
    return { page, isDone: false, continueCursor };
  };

  const identity = <NamePart extends string>(
    name: NamePart,
    containerKey: string | null = null,
  ): Identity<NamePart, Scope> => {
    const value = `${runtimeScope}:${name}:${next++}` as Identity<NamePart, Scope>;
    identityMeta.set(value, { names: new Set([name]), containerKey });
    GLOBAL_IDENTITIES.set(value, { runtimeScope, name });
    return value;
  };

  const addIdentityView = (value: string, name: string): void => {
    const meta = identityMeta.get(value);
    if (meta === undefined) throw new TypeError("unknown identity");
    meta.names.add(name);
  };

  const assertIdentity = (
    value: string,
    name: string,
    containerKey: string,
    label: string,
  ): void => {
    const meta = identityMeta.get(value);
    if (meta?.names.has(name) !== true || meta.containerKey !== containerKey) {
      throw new TypeError(`${label} belongs to another container, field, epoch, or causal kind`);
    }
  };

  const assertGroupId = (value: GroupId<Scope>): void => {
    const meta = GLOBAL_IDENTITIES.get(value);
    if (meta?.runtimeScope !== runtimeScope || meta.name !== "group") {
      throw new TypeError("group id belongs to another field, epoch, or causal kind");
    }
  };

  const assertScalar = (value: ScalarId<Scope>, containerKey: string): void => {
    assertIdentity(value.operationId, "operation", containerKey, "scalar id");
    const meta = identityMeta.get(value.operationId);
    if (
      !Number.isSafeInteger(value.scalarOffset) ||
      value.scalarOffset < 0 ||
      meta?.scalarCount === undefined ||
      value.scalarOffset >= meta.scalarCount
    ) {
      throw new TypeError("scalar id has an invalid Unicode-scalar offset");
    }
  };

  const assertAuthor = (author: GroupAuthor<Scope>, handleScope: Scope): Staged => {
    ensureOpen();
    if (staged === null || author !== staged.author || author[AUTHOR] !== handleScope) {
      const error = new TypeError("GroupAuthor belongs to another field, epoch, or callback");
      const origin = AUTHOR_STAGES.get(author);
      if (origin?.active === true && origin.poisoned === null) origin.poisoned = error;
      throw error;
    }
    staged.operations += 1;
    return staged;
  };

  const assertRefProvenance = (candidate: object): void => {
    const branded = candidate as {
      readonly [REFERENCE]?: { scope: unknown; kind: ContainerKind };
      readonly kind?: ContainerKind;
    };
    if (
      branded[REFERENCE]?.scope !== scope ||
      branded[REFERENCE].kind !== branded.kind ||
      mintedRefs.get(candidate) !== branded.kind
    ) {
      throw new TypeError("container ref belongs to another field, epoch, or kind");
    }
  };

  const validateSelectorValue = (value: unknown): void => {
    visitRefs(value, assertRefProvenance);
  };

  const recordValue = (
    author: GroupAuthor<Scope>,
    handleScope: Scope,
    containerKey: string,
    value?: unknown,
    refUse: "owner" | "selector" = "owner",
  ): OperationResult<Scope> => {
    const current = assertAuthor(author, handleScope);
    try {
      visitRefs(value, (candidate) => {
        assertRefProvenance(candidate);
        const created = current.created.get(candidate);
        if (refUse === "selector") {
          if (created === undefined && !containers.has(candidate)) {
            throw new TypeError("unknown container ref selector");
          }
          return;
        }
        if (created === undefined) {
          throw new TypeError("container ref must be published by its creating group");
        }
        created.publications += 1;
      });
    } catch (error) {
      if (current.poisoned === null) {
        current.poisoned = error instanceof Error ? error : new Error(String(error));
      }
      throw error;
    }
    return { id: identity("operation", containerKey) as OperationId<Scope> };
  };

  const makeHandle = <Kind extends ContainerKind>(kind: Kind): ContainerHandleFor<Scope, Kind> => {
    const brand = { [HANDLE]: { scope, kind } };
    const handleKey = `${runtimeScope}:handle:${next++}`;
    const readList = async ({
      paginationOpts,
    }: {
      paginationOpts: PaginationOpts;
    }): Promise<Page<never>> => readPage(`${handleKey}:list`, [], paginationOpts);
    const checkSequencePosition = (value: SequencePosition<Scope>): void => {
      if (value.afterPositionId !== null) {
        assertIdentity(value.afterPositionId, "position:sequence", handleKey, "sequence position");
      }
    };
    const checkTreePosition = (value: TreePosition<Scope>): void => {
      if (value.parentNodeId !== null) {
        assertIdentity(value.parentNodeId, "node", handleKey, "tree parent node id");
      }
      if (value.afterPositionId !== null) {
        assertIdentity(value.afterPositionId, "position:tree", handleKey, "tree position");
      }
    };
    const poisonOnFailure = (check: () => void): void => {
      try {
        check();
      } catch (error) {
        if (staged !== null && staged.poisoned === null) {
          staged.poisoned = error instanceof Error ? error : new Error(String(error));
        }
        throw error;
      }
    };
    const position = {
      capture: async ({ index }: { index: number }): Promise<SequencePosition<Scope>> => {
        ensureOpen();
        safeIndex(index);
        return { afterPositionId: null };
      },
      locate: async ({
        position: sequencePosition,
      }: {
        position: SequencePosition<Scope>;
      }): Promise<number> => {
        ensureOpen();
        checkSequencePosition(sequencePosition);
        return 0;
      },
    };
    const operation = (group: GroupAuthor<Scope>, value?: unknown): OperationResult<Scope> =>
      recordValue(group, scope, handleKey, value);

    if (kind === "count") {
      return {
        ...brand,
        add: ({ group, delta }: { group: GroupAuthor<Scope>; delta: bigint }) => {
          const result = operation(group);
          poisonOnFailure(() => {
            if (typeof delta !== "bigint") throw new TypeError("count delta must be a bigint");
          });
          return result;
        },
        read: {
          get: async () => {
            ensureOpen();
            return 0n;
          },
        },
      } as unknown as ContainerHandleFor<Scope, Kind>;
    }
    if (kind === "text") {
      return {
        ...brand,
        insert: ({
          group,
          position: textPosition,
          text,
        }: {
          group: GroupAuthor<Scope>;
          position: TextPosition<Scope>;
          text: string;
        }) => {
          const result = operation(group);
          poisonOnFailure(() => {
            if (textPosition.afterScalarId !== null) {
              assertScalar(textPosition.afterScalarId, handleKey);
            }
          });
          const scalarCount = Array.from(text).length;
          const meta = identityMeta.get(result.id);
          if (meta !== undefined) meta.scalarCount = scalarCount;
          return { id: result.id, scalarCount };
        },
        retract: ({
          group,
          scalarIds,
        }: {
          group: GroupAuthor<Scope>;
          scalarIds: readonly ScalarId<Scope>[];
        }) => {
          const result = operation(group);
          poisonOnFailure(() => {
            for (const scalarId of scalarIds) assertScalar(scalarId, handleKey);
          });
          return result;
        },
        mark: {
          assign: ({
            group,
            scalarIds,
            value,
          }: {
            group: GroupAuthor<Scope>;
            scalarIds: readonly ScalarId<Scope>[];
            key: string;
            value: CrdtValue<Scope>;
          }) => {
            const result = operation(group, value);
            poisonOnFailure(() => {
              for (const scalarId of scalarIds) assertScalar(scalarId, handleKey);
            });
            return result;
          },
          retract: ({
            group,
            scalarIds,
          }: {
            group: GroupAuthor<Scope>;
            scalarIds: readonly ScalarId<Scope>[];
            key: string;
          }) => {
            const result = operation(group);
            poisonOnFailure(() => {
              for (const scalarId of scalarIds) assertScalar(scalarId, handleKey);
            });
            return result;
          },
        },
        read: {
          get: async ({ id }: { id: ScalarId<Scope> }) => {
            ensureOpen();
            assertScalar(id, handleKey);
            return null;
          },
          list: readList,
          mark: {
            get: async ({ scalarId }: { scalarId: ScalarId<Scope>; key: string }) => {
              ensureOpen();
              assertScalar(scalarId, handleKey);
              return null;
            },
            list: async ({
              scalarId,
              paginationOpts,
            }: {
              scalarId: ScalarId<Scope>;
              paginationOpts: PaginationOpts;
            }) => {
              assertScalar(scalarId, handleKey);
              return readPage(
                `${handleKey}:mark:${scalarId.operationId}:${scalarId.scalarOffset}`,
                [],
                paginationOpts,
              );
            },
          },
        },
        position: {
          capture: async ({ index }: { index: number }) => {
            ensureOpen();
            safeIndex(index);
            return { afterScalarId: null };
          },
          locate: async ({ position: textPosition }: { position: TextPosition<Scope> }) => {
            ensureOpen();
            if (textPosition.afterScalarId !== null) {
              assertScalar(textPosition.afterScalarId, handleKey);
            }
            return 0;
          },
        },
      } as unknown as ContainerHandleFor<Scope, Kind>;
    }
    if (kind === "register") {
      return {
        ...brand,
        assign: ({ group, value }: { group: GroupAuthor<Scope>; value: CrdtValue<Scope> }) =>
          operation(group, value),
        read: {
          get: async () => {
            ensureOpen();
            return null;
          },
        },
      } as unknown as ContainerHandleFor<Scope, Kind>;
    }
    if (kind === "set") {
      return {
        ...brand,
        add: ({ group, value }: { group: GroupAuthor<Scope>; value: CrdtValue<Scope> }) =>
          operation(group, value),
        retract: ({ group, value }: { group: GroupAuthor<Scope>; value: CrdtValue<Scope> }) =>
          recordValue(group, scope, handleKey, value, "selector"),
        read: {
          has: async ({ value }: { value: CrdtValue<Scope> }) => {
            ensureOpen();
            validateSelectorValue(value);
            return false;
          },
          list: readList,
        },
      } as unknown as ContainerHandleFor<Scope, Kind>;
    }
    if (kind === "map") {
      return {
        ...brand,
        assign: ({
          group,
          value,
        }: {
          group: GroupAuthor<Scope>;
          key: string;
          value: CrdtValue<Scope>;
        }) => operation(group, value),
        retract: ({ group }: { group: GroupAuthor<Scope>; key: string }) => operation(group),
        read: {
          get: async () => {
            ensureOpen();
            return null;
          },
          list: readList,
        },
      } as unknown as ContainerHandleFor<Scope, Kind>;
    }
    if (kind === "sequence") {
      return {
        ...brand,
        insert: ({
          group,
          position: sequencePosition,
          value,
        }: {
          group: GroupAuthor<Scope>;
          position: SequencePosition<Scope>;
          value: CrdtValue<Scope>;
        }) => {
          const result = operation(group, value);
          poisonOnFailure(() => checkSequencePosition(sequencePosition));
          addIdentityView(result.id, "element");
          addIdentityView(result.id, "position:sequence");
          return {
            id: result.id as unknown as ElementId<Scope>,
            operationId: result.id,
            positionId: result.id as unknown as PositionId<Scope, "sequence">,
          };
        },
        move: ({
          group,
          elementId,
          position: sequencePosition,
        }: {
          group: GroupAuthor<Scope>;
          elementId: ElementId<Scope>;
          position: SequencePosition<Scope>;
        }) => {
          const result = operation(group);
          poisonOnFailure(() => {
            assertIdentity(elementId, "element", handleKey, "sequence element id");
            checkSequencePosition(sequencePosition);
          });
          addIdentityView(result.id, "position:sequence");
          return {
            id: result.id as unknown as PositionId<Scope, "sequence">,
            operationId: result.id,
          };
        },
        retract: ({
          group,
          elementId,
        }: {
          group: GroupAuthor<Scope>;
          elementId: ElementId<Scope>;
        }) => {
          const result = operation(group);
          poisonOnFailure(() =>
            assertIdentity(elementId, "element", handleKey, "sequence element id"),
          );
          return result;
        },
        read: {
          get: async ({ id }: { id: ElementId<Scope> }) => {
            ensureOpen();
            assertIdentity(id, "element", handleKey, "sequence element id");
            return null;
          },
          list: readList,
        },
        position,
      } as unknown as ContainerHandleFor<Scope, Kind>;
    }
    return {
      ...brand,
      insert: ({
        group,
        position: treePosition,
        value,
      }: {
        group: GroupAuthor<Scope>;
        position: TreePosition<Scope>;
        value: CrdtValue<Scope>;
      }) => {
        const result = operation(group, value);
        poisonOnFailure(() => checkTreePosition(treePosition));
        addIdentityView(result.id, "node");
        addIdentityView(result.id, "position:tree");
        return {
          id: result.id as unknown as NodeId<Scope>,
          operationId: result.id,
          positionId: result.id as unknown as PositionId<Scope, "tree">,
        };
      },
      move: ({
        group,
        nodeId,
        position: treePosition,
      }: {
        group: GroupAuthor<Scope>;
        nodeId: NodeId<Scope>;
        position: TreePosition<Scope>;
      }) => {
        const result = operation(group);
        poisonOnFailure(() => {
          assertIdentity(nodeId, "node", handleKey, "tree node id");
          checkTreePosition(treePosition);
        });
        addIdentityView(result.id, "position:tree");
        return {
          id: result.id as unknown as PositionId<Scope, "tree">,
          operationId: result.id,
        };
      },
      retract: ({ group, nodeId }: { group: GroupAuthor<Scope>; nodeId: NodeId<Scope> }) => {
        const result = operation(group);
        poisonOnFailure(() => assertIdentity(nodeId, "node", handleKey, "tree node id"));
        return result;
      },
      read: {
        get: async ({ id }: { id: NodeId<Scope> }) => {
          ensureOpen();
          assertIdentity(id, "node", handleKey, "tree node id");
          return null;
        },
        list: async ({
          parentNodeId,
          paginationOpts,
        }: {
          parentNodeId: NodeId<Scope> | null;
          paginationOpts: PaginationOpts;
        }) => {
          if (parentNodeId !== null) {
            assertIdentity(parentNodeId, "node", handleKey, "tree parent node id");
          }
          return readPage(
            `${handleKey}:children:${parentNodeId === null ? "root" : parentNodeId}`,
            [],
            paginationOpts,
          );
        },
      },
      position: {
        capture: async ({
          parentNodeId,
          index,
        }: {
          parentNodeId: NodeId<Scope> | null;
          index: number;
        }) => {
          ensureOpen();
          if (parentNodeId !== null) {
            assertIdentity(parentNodeId, "node", handleKey, "tree parent node id");
          }
          safeIndex(index);
          return { parentNodeId, afterPositionId: null };
        },
        locate: async ({ position: treePosition }: { position: TreePosition<Scope> }) => {
          ensureOpen();
          checkTreePosition(treePosition);
          return {
            parentNodeId: treePosition.parentNodeId,
            index: 0,
          };
        },
      },
    } as unknown as ContainerHandleFor<Scope, Kind>;
  };

  const orderedRefusals = (
    records: ReadonlyMap<
      GroupId<Scope>,
      Readonly<{ refusal: Refusal<Scope>; dependsOn: readonly GroupId<Scope>[] }>
    > = refusals,
  ): readonly Refusal<Scope>[] => {
    const pending = new Map(records);
    const ordered: Refusal<Scope>[] = [];
    while (pending.size > 0) {
      const eligible = [...pending.entries()]
        .filter(([id]) =>
          [...pending.values()].every((candidate) => !candidate.dependsOn.includes(id)),
        )
        .sort(([left], [right]) => compareUtf8(String(right), String(left)));
      if (eligible.length === 0) throw new TypeError("refusal dependencies contain a cycle");
      for (const [id, record] of eligible) {
        ordered.push(record.refusal);
        pending.delete(id);
      }
    }
    return ordered;
  };

  const field: TestField<Scope, RootKind, RootValue> = {
    epoch: `${runtimeScope}:epoch` as Epoch,
    root: makeHandle(args.rootKind) as ContainerHandleFor<Scope, RootKind, RootValue>,
    group: {
      create: async <Result>({
        operations,
      }: {
        operations: (group: GroupAuthor<Scope>) => Result;
      }) => {
        ensureAuthorable();
        if (staged !== null) {
          const error = new TypeError("nested groups are not allowed");
          if (staged.poisoned === null) staged.poisoned = error;
          throw error;
        }
        const author = Object.freeze({ [AUTHOR]: scope }) as GroupAuthor<Scope>;
        const current: Staged = {
          author,
          operations: 0,
          created: new Map(),
          poisoned: null,
          active: true,
        };
        AUTHOR_STAGES.set(author, current);
        staged = current;
        try {
          const result = operations(author);
          if (isThenable(result)) {
            void Promise.resolve(result).catch(() => undefined);
            throw new TypeError("group operations callback must be synchronous");
          }
          if (current.poisoned !== null) throw current.poisoned;
          if (current.operations === 0) throw new TypeError("empty group");
          for (const created of current.created.values()) {
            if (created.publications !== 1) {
              throw new TypeError("dynamic container ref must be published exactly once");
            }
          }
          for (const created of current.created.values()) {
            containers.set(created.ref, { state: "active", handle: created.handle });
          }
          const id = identity("group") as GroupId<Scope>;
          groups.set(id, true);
          current.active = false;
          status = Object.freeze({ ...status, dirty: true });
          notifyStatus();
          notifyInvalidation();
          return { id, result };
        } finally {
          current.active = false;
          staged = null;
        }
      },
      visibility: {
        get: async ({ id }) => {
          ensureOpen();
          assertGroupId(id);
          return groups.has(id) ? { id, visible: groups.get(id)! } : null;
        },
        assign: async ({ targetGroupId, visible }) => {
          ensureAuthorable();
          if (staged !== null) {
            const error = new TypeError(
              "visibility assignment cannot run inside an ordinary group",
            );
            if (staged.poisoned === null) staged.poisoned = error;
            throw error;
          }
          assertGroupId(targetGroupId);
          if (!groups.has(targetGroupId)) throw new TypeError("unknown or wrong-field group");
          groups.set(targetGroupId, visible);
          const result = {
            id: identity("group") as GroupId<Scope>,
            operationId: identity("operation") as OperationId<Scope>,
          };
          status = Object.freeze({ ...status, dirty: true });
          notifyStatus();
          notifyInvalidation();
          return result;
        },
      },
    },
    container: {
      create: <Kind extends ContainerKind>({
        group,
        kind,
      }: {
        group: GroupAuthor<Scope>;
        kind: Kind;
      }): ContainerCreateResult<Scope, Kind> => {
        const current = assertAuthor(group, scope);
        if (!CONTAINER_KINDS.has(kind)) {
          const error = new TypeError("container kind is unknown");
          if (current.poisoned === null) current.poisoned = error;
          throw error;
        }
        const operationId = identity("operation") as OperationId<Scope>;
        addIdentityView(operationId, `container:${kind}`);
        const id = operationId as unknown as ContainerId<Scope, Kind>;
        const ref = Object.freeze({ id, kind, [REFERENCE]: { scope, kind } }) as ContainerRef<
          Scope,
          Kind
        >;
        mintedRefs.set(ref, kind);
        const handle = makeHandle(kind);
        current.created.set(ref, { publications: 0, kind, ref, handle });
        return {
          id,
          operationId,
          ref,
          handle,
        };
      },
      get: async <Kind extends ContainerKind>({ ref }: { ref: ContainerRef<Scope, Kind> }) => {
        ensureOpen();
        if (
          !(REFERENCE in ref) ||
          ref[REFERENCE].scope !== scope ||
          ref[REFERENCE].kind !== ref.kind ||
          mintedRefs.get(ref) !== ref.kind
        ) {
          throw new TypeError("forged, wrong-kind, or wrong-field container ref");
        }
        const known = containers.get(ref);
        if (known === undefined) return null;
        if (known.state === "dormant") return { state: "dormant" };
        return { state: "active", handle: known.handle as ContainerHandleFor<Scope, Kind> };
      },
    },
    subscribe: ({ listener }) => {
      ensureOpen();
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    flush: async () => {
      ensureOpen();
    },
    close: async () => {
      if (status.lifecycle === "closed") return;
      status = Object.freeze({ ...status, lifecycle: "closed" });
      notifyStatus();
      listeners.clear();
      statusListeners.clear();
    },
    status: {
      get: () => status,
      subscribe: ({ listener }) => {
        try {
          listener(status);
        } catch {
          // Observation cannot alter the field lifecycle.
        }
        if (status.lifecycle === "closed") return () => undefined;
        statusListeners.add(listener);
        return () => statusListeners.delete(listener);
      },
    },
    refusal: {
      get: async ({ id }) => {
        ensureOpen();
        assertGroupId(id);
        return refusals.get(id)?.refusal ?? null;
      },
      list: async ({ paginationOpts }) =>
        readPage(`${runtimeScope}:refusal:list`, orderedRefusals(), paginationOpts),
      remove: async ({ id }) => {
        ensureOpen();
        assertGroupId(id);
        if ([...refusals.values()].some((candidate) => candidate.dependsOn.includes(id))) {
          throw new TypeError("a retained refusal causally depends on the target");
        }
        if (!refusals.delete(id)) return;
        status = Object.freeze({ ...status, refused: refusals.size });
        notifyStatus();
        notifyInvalidation();
      },
    },
  };
  TEST_RECOVERY_CONTROLS.set(field, {
    set: ({ dirty, error, refusals: nextRefusals }) => {
      ensureOpen();
      const candidateRefusals = new Map<
        GroupId<Scope>,
        Readonly<{ refusal: Refusal<Scope>; dependsOn: readonly GroupId<Scope>[] }>
      >();
      for (const candidate of nextRefusals) {
        if (candidateRefusals.has(candidate.id)) throw new TypeError("duplicate refusal id");
        if (!groups.has(candidate.id)) throw new TypeError("unknown refusal group id");
        const cause = normalizeCause(candidate.cause);
        candidateRefusals.set(candidate.id, {
          refusal: Object.freeze({ id: candidate.id, cause }),
          dependsOn: candidate.dependsOn,
        });
      }
      for (const candidate of candidateRefusals.values()) {
        if (candidate.dependsOn.some((id) => !candidateRefusals.has(id))) {
          throw new TypeError("unknown refusal dependency");
        }
      }
      void orderedRefusals(candidateRefusals);
      refusals.clear();
      for (const [id, candidate] of candidateRefusals) refusals.set(id, candidate);
      const boundedError = error === null ? null : normalizeCause(error);
      status = Object.freeze({ ...status, dirty, error: boundedError, refused: refusals.size });
      notifyStatus();
      notifyInvalidation();
    },
  } as TestRecoveryControl<Scope> as TestRecoveryControl<unknown>);
  return field;
}
