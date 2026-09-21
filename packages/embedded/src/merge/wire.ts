import type * as binding from "./binding";
import { ContainerKind } from "./operation";
import { compareBytes } from "./identity";
import { base64, unbase64 } from "../lib/base64";
import { record } from "../lib/record";

/**
 * The materialized-read wire: what a bound field asks its backend and what comes back. Every
 * method is named here with its argument and result shape; `Request` carries the argument toward
 * the native reader and `Result` carries the result back, so nothing crosses this boundary
 * untyped.
 */
interface Read<Args, Result> {
  readonly args: Args;
  readonly result: Result;
}
type Empty = Record<never, never>;
type Paged = { paginationOpts: binding.PaginationOpts };
type Placed<S, K extends "sequence" | "text" | "tree"> = { position?: binding.Position<S, K> };
type Capture = { index: bigint; affinity: "left" | "right" };
type Activity = "active" | "dormant" | null;
type TextScalar<S> = { id: binding.ScalarId<S>; value: string };
type TextMark<S> = {
  key: string;
  operationId: binding.OperationId<S>;
  value: binding.FieldValue<S>;
};
type TextRun<S> = {
  text: string;
  scalarIds: readonly binding.ScalarId<S>[];
  marks: readonly TextMark<S>[];
};
type Value<S> = binding.FieldValue<S>;

interface Kinds<S> {
  register: { get: Read<Empty, binding.RegisterEntry<S, Value<S>> | null> };
  count: { get: Read<Empty, bigint> };
  set: {
    has: Read<{ value: Value<S> }, boolean>;
    list: Read<Paged, binding.Page<Value<S>>>;
  };
  map: {
    get: Read<{ key: string }, binding.MapEntry<S, Value<S>> | null>;
    list: Read<Paged, binding.Page<binding.MapEntry<S, Value<S>>>>;
  };
  sequence: {
    get: Read<{ id: binding.ElementId<S> }, binding.SequenceEntry<S, Value<S>> | null>;
    list: Read<Paged & Placed<S, "sequence">, binding.Page<binding.SequenceEntry<S, Value<S>>>>;
    "position.capture": Read<Capture, binding.Position<S, "sequence">>;
  };
  tree: {
    get: Read<{ id: binding.NodeId<S> }, binding.TreeEntry<S, Value<S>> | null>;
    list: Read<
      { parentNodeId: binding.NodeId<S> | null } & Paged & Placed<S, "tree">,
      binding.Page<binding.TreeEntry<S, Value<S>>>
    >;
    "position.capture": Read<
      Capture & { parentNodeId: binding.NodeId<S> | null },
      binding.Position<S, "tree">
    >;
  };
  text: {
    get: Read<{ id: binding.ScalarId<S> }, TextScalar<S> | null>;
    list: Read<Paged & Placed<S, "text">, binding.Page<TextRun<S>>>;
    "position.capture": Read<Capture, binding.Position<S, "text">>;
    "mark.list": Read<{ scalarId: binding.ScalarSelector<S> } & Paged, binding.Page<TextMark<S>>>;
  };
}
interface Common {
  activity: Read<Empty, Activity>;
}
type Methods<S, K extends ContainerKind> = Kinds<S>[K] & Common;
export type Method<K extends ContainerKind> = keyof Methods<unknown, K> & string;
export type Args<S, K extends ContainerKind, M extends Method<K>> =
  Methods<S, K>[M] extends Read<infer A, unknown> ? A : never;
export type Result<S, K extends ContainerKind, M extends Method<K>> =
  Methods<S, K>[M] extends Read<unknown, infer R> ? R : never;
export interface Address<S, K extends ContainerKind = ContainerKind> {
  readonly kind: K;
  readonly ref: binding.ContainerRef<S, K> | null;
}
export interface Request<S, K extends ContainerKind, M extends Method<K>> {
  readonly address: Address<S, K>;
  readonly method: M;
  readonly args: Args<S, K, M>;
}

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type Token = binding.Identity<unknown, unknown>;
type Encoder<A> = (args: A) => Json;
type Decoder<T> = (value: unknown) => T;

const invalid = (what: string): never => {
  throw new Error(`Invalid ${what}`);
};
const fields = (input: unknown, what: string): Record<string, unknown> =>
  record(input) ?? invalid(what);

// Application input toward the wire: each encoder is the runtime check behind the TypeScript
// brand, so a value from another field, epoch, or kind is refused before it reaches the reader.

const string = (input: unknown, what = "string"): string =>
  typeof input === "string" ? input : invalid(what);
const boolean = (input: unknown, what = "boolean"): boolean =>
  typeof input === "boolean" ? input : invalid(what);
const integer = (input: unknown, what = "integer"): bigint =>
  typeof input === "string" && /^-?\d+$/.test(input) ? BigInt(input) : invalid(what);
const array = (input: unknown, what: string): unknown[] =>
  Array.isArray(input) ? input : invalid(what);
const bytes = (input: unknown, what: string): ArrayBuffer =>
  input instanceof Uint8Array
    ? Uint8Array.from(input).buffer
    : Uint8Array.from(array(input, what), (b) =>
        typeof b === "number" && Number.isInteger(b) && b >= 0 && b <= 255 ? b : invalid(what),
      ).buffer;
const nullable =
  <T>(decode: Decoder<T>): Decoder<T | null> =>
  (input) =>
    input === null || input === undefined ? null : decode(input);
const list =
  <T>(decode: Decoder<T>, what: string): Decoder<readonly T[]> =>
  (input) =>
    Object.freeze(array(input, what).map(decode));
const page =
  <T>(decode: Decoder<T>): Decoder<binding.Page<T>> =>
  (input) => {
    const object = fields(input, "page");
    return Object.freeze({
      page: list(decode, "page")(object.page),
      isDone: boolean(object.isDone, "page"),
      continueCursor: string(object.continueCursor, "page cursor"),
    });
  };

/** An application identity: opaque bytes and their key, which travel together or not at all. */
export const Identity = {
  decode<S, K>(input: unknown): binding.Identity<S, K> {
    const object = fields(input, "causal identity");
    return Object.freeze({
      bytes: bytes(object.bytes, "causal identity"),
      key: string(object.key, "causal identity"),
    });
  },
  /** Anything shaped otherwise is refused here, before it reaches the reader. */
  encode(value: unknown): { bytes: number[]; key: string } {
    if (
      value === null ||
      typeof value !== "object" ||
      !("bytes" in value && "key" in value) ||
      !(value.bytes instanceof ArrayBuffer) ||
      typeof value.key !== "string"
    ) {
      return invalid("causal identity");
    }
    return { bytes: [...new Uint8Array(value.bytes)], key: value.key };
  },
};
const optionalToken = (value: Token | null | undefined): Json =>
  value === null || value === undefined ? null : Identity.encode(value);

export const Pagination = {
  encode(value: binding.PaginationOpts): { numItems: number; cursor: string | null } {
    if (
      !value ||
      !Number.isSafeInteger(value.numItems) ||
      value.numItems < 1 ||
      value.numItems > 64 ||
      (value.cursor !== null &&
        (typeof value.cursor !== "string" || new TextEncoder().encode(value.cursor).length > 256))
    )
      invalid("paginationOpts");
    return { numItems: value.numItems, cursor: value.cursor };
  },
};

const selector = (
  value: binding.ScalarSelector<unknown>,
): { operationId: { bytes: number[]; key: string }; scalarOffset: number } => {
  if (
    !value ||
    !Number.isSafeInteger(value.scalarOffset) ||
    value.scalarOffset < 0 ||
    value.scalarOffset > 32767
  )
    invalid("scalar offset");
  return { operationId: Identity.encode(value.operationId), scalarOffset: value.scalarOffset };
};

export const ScalarId = {
  decode<S>(input: unknown): binding.ScalarId<S> {
    const object = fields(input, "scalar identity");
    const offset = object.scalarOffset;
    return Object.freeze({
      bytes: bytes(object.bytes, "scalar identity"),
      key: string(object.key, "scalar identity"),
      operationId: Identity.decode<S, "operation">(object.operationId),
      scalarOffset:
        typeof offset === "number" && Number.isSafeInteger(offset) && offset >= 0 && offset <= 32767
          ? offset
          : invalid("scalar offset"),
    });
  },
  encode(value: binding.ScalarId<unknown>): Json {
    return { ...Identity.encode(value), ...selector(value) };
  },
};

const capture = (value: Capture): { index: string; affinity: "left" | "right" } => {
  if (
    typeof value.index !== "bigint" ||
    value.index < 0n ||
    value.index > 0xffff_ffff_ffff_ffffn ||
    (value.affinity !== "left" && value.affinity !== "right")
  )
    throw new Error("Position requires a bigint gap and explicit affinity");
  return { index: value.index.toString(), affinity: value.affinity };
};
const key = (value: string): string => (typeof value === "string" ? value : invalid("key"));
const paged = (args: Paged): Json => ({ paginationOpts: Pagination.encode(args.paginationOpts) });
const placed = (args: Paged & Placed<unknown, "sequence" | "text" | "tree">): Json => ({
  paginationOpts: Pagination.encode(args.paginationOpts),
  position: optionalToken(args.position),
});
const empty = (): Json => ({});
const identified = (args: { id: Token }): Json => ({ id: Identity.encode(args.id) });

/** The container reference an object field value is, or `undefined` for a plain object. */
const containerRef = (input: {
  readonly [key: string]: unknown;
}): binding.ContainerRef<unknown> | undefined => {
  if (Object.keys(input).length !== 2) return undefined;
  const kind = ContainerKind.decode(input.kind);
  const id = input.id;
  return kind === undefined ||
    id === null ||
    typeof id !== "object" ||
    !("bytes" in id && "key" in id) ||
    !(id.bytes instanceof ArrayBuffer) ||
    typeof id.key !== "string"
    ? undefined
    : { id: { bytes: id.bytes, key: id.key }, kind };
};

const kind = (input: unknown): ContainerKind =>
  ContainerKind.decode(input) ?? invalid("container kind");

/** A field value: tagged on the wire, with exact integers and float bits. */
export const FieldValue = {
  decode<S>(input: unknown): Value<S> {
    const object = fields(input, "field value");
    switch (object.type) {
      case "null":
        return null;
      case "boolean":
        return boolean(object.value, "boolean value");
      case "string":
        return string(object.value, "string value");
      case "integer":
        return integer(object.value, "integer value");
      case "float": {
        const bits = string(object.bits, "float value");
        if (!/^[0-9a-f]{16}$/.test(bits)) invalid("float value");
        const view = new DataView(new ArrayBuffer(8));
        view.setBigUint64(0, BigInt(`0x${bits}`));
        return view.getFloat64(0);
      }
      case "bytes":
        return unbase64(string(object.base64, "byte value")).buffer;
      case "container":
        return Object.freeze({ id: Identity.decode<S, never>(object.id), kind: kind(object.kind) });
      case "array":
        return list(FieldValue.decode<S>, "array value")(object.items);
      case "object":
        return Object.freeze(
          Object.fromEntries(
            array(object.entries, "object value").map((entry) => {
              const item = fields(entry, "object entry");
              return [string(item.key, "object key"), FieldValue.decode<S>(item.value)];
            }),
          ),
        );
      default:
        return invalid("field value");
    }
  },
  /** The input is checked structurally, so a caller outside the TypeScript contract is refused. */
  encode(input: unknown): Json {
    if (input === null) return { type: "null" };
    if (typeof input === "boolean" || typeof input === "string")
      return { type: typeof input, value: input };
    if (typeof input === "bigint") return { type: "integer", value: input.toString() };
    if (typeof input === "number") {
      const bits = new DataView(new ArrayBuffer(8));
      bits.setFloat64(0, input);
      return {
        type: "float",
        bits: (Number.isNaN(input) ? 0x7ff8000000000000n : bits.getBigUint64(0))
          .toString(16)
          .padStart(16, "0"),
      };
    }
    if (input instanceof ArrayBuffer) {
      return { type: "bytes", base64: base64(new Uint8Array(input)) };
    }
    if (Array.isArray(input)) return { type: "array", items: input.map(FieldValue.encode) };
    const object = fields(input, "field value");
    const ref = containerRef(object);
    if (ref !== undefined)
      return { type: "container", id: Identity.encode(ref.id), kind: ref.kind };
    return {
      type: "object",
      entries: Object.entries(object)
        .sort(([a], [b]) => compareBytes(new TextEncoder().encode(a), new TextEncoder().encode(b)))
        .map(([name, item]) => ({ key: name, value: FieldValue.encode(item) })),
    };
  },
};

const registerEntry = <S>(input: unknown): binding.RegisterEntry<S, Value<S>> => {
  const object = fields(input, "register entry");
  return Object.freeze({
    operationId: Identity.decode<S, "operation">(object.operationId),
    value: FieldValue.decode<S>(object.value),
  });
};
const mapEntry = <S>(input: unknown): binding.MapEntry<S, Value<S>> => {
  const object = fields(input, "map entry");
  return Object.freeze({
    key: string(object.key, "map key"),
    operationId: Identity.decode<S, "operation">(object.operationId),
    value: FieldValue.decode<S>(object.value),
  });
};
const sequenceEntry = <S>(input: unknown): binding.SequenceEntry<S, Value<S>> => {
  const object = fields(input, "sequence entry");
  return Object.freeze({
    id: Identity.decode<S, "element">(object.id),
    positionId: Identity.decode<S, "position:sequence">(object.positionId),
    value: FieldValue.decode<S>(object.value),
  });
};
const treeEntry = <S>(input: unknown): binding.TreeEntry<S, Value<S>> => {
  const object = fields(input, "tree entry");
  return Object.freeze({
    id: Identity.decode<S, "node">(object.id),
    parentNodeId: nullable(Identity.decode<S, "node">)(object.parentNodeId),
    positionId: Identity.decode<S, "position:tree">(object.positionId),
    value: FieldValue.decode<S>(object.value),
  });
};
const textScalar = <S>(input: unknown): TextScalar<S> => {
  const object = fields(input, "text scalar");
  return Object.freeze({ id: ScalarId.decode<S>(object.id), value: string(object.value, "text") });
};
const textMark = <S>(input: unknown): TextMark<S> => mapEntry<S>(input);
// The journal records a run's text and scalars; a materialized read also carries its marks.
const changedText = <S>(input: unknown): Omit<TextRun<S>, "marks"> => {
  const object = fields(input, "text run");
  return Object.freeze({
    text: string(object.text, "text"),
    scalarIds: list(ScalarId.decode<S>, "scalar identities")(object.scalarIds),
  });
};
const textRun = <S>(input: unknown): TextRun<S> =>
  Object.freeze({
    ...changedText<S>(input),
    marks: list(textMark<S>, "text marks")(fields(input, "text run").marks),
  });
const activity = (input: unknown): Activity =>
  input === null || input === "active" || input === "dormant" ? input : invalid("activity");

/** A failure cause as a listener may keep it: a bounded message and an optional code. */
export const Cause = {
  decode(input: unknown): { code?: string; message: string } {
    const object = fields(input, "cause");
    const message = string(object.message, "cause message");
    return Object.freeze({
      message: Array.from(message).slice(0, 512).join(""),
      ...(object.code === undefined ? {} : { code: string(object.code, "cause code") }),
    });
  },
};

const changedContainer = <S>(input: unknown): binding.ChangedContainer<S> => {
  const object = fields(input, "changed container");
  const containerKind = kind(object.kind);
  const ref = object.ref === null || object.ref === undefined ? null : fields(object.ref, "ref");
  return Object.freeze({
    kind: containerKind,
    ref:
      ref === null
        ? null
        : Object.freeze({ id: Identity.decode<S, never>(ref.id), kind: kind(ref.kind) }),
  });
};
const origin = <S>(input: unknown): binding.MaterializedChange<S>["origin"] => {
  const object = fields(input, "change origin");
  switch (object.type) {
    case "authoring":
    case "import": {
      const groupId = Identity.decode<S, "group">(object.groupId);
      if (object.groupKind === "ordinary")
        return Object.freeze({ type: object.type, groupId, groupKind: "ordinary" });
      if (object.groupKind !== "visibility") invalid("change origin");
      return Object.freeze({
        type: object.type,
        groupId,
        groupKind: "visibility",
        targetGroupId: Identity.decode<S, "group">(object.targetGroupId),
        visible: boolean(object.visible, "change origin"),
      });
    }
    case "recovery":
      if (object.action !== "refusalRemove") invalid("change origin");
      return Object.freeze({
        type: "recovery",
        groupId: Identity.decode<S, "group">(object.groupId),
        action: "refusalRemove",
      });
    case "restore":
      return Object.freeze({
        type: "restore",
        previousEpoch: integer(object.previousEpoch, "epoch"),
        epoch: integer(object.epoch, "epoch"),
      });
    case "baseline":
      return Object.freeze({ type: "baseline" });
    default:
      return invalid("change origin");
  }
};
function change<S>(input: unknown): binding.MaterializedChange<S> {
  const object = fields(input, "change");
  const base = {
    version: integer(object.version, "change version"),
    isLast: boolean(object.isLast, "change"),
    origin: origin<S>(object.origin),
    container: changedContainer<S>(object.container),
    owners: list(changedContainer<S>, "change owners")(object.owners),
  };
  const element = Identity.decode<S, "element">;
  switch (object.type) {
    case "reset":
      return Object.freeze({ ...base, type: "reset" });
    case "register":
      return Object.freeze({
        ...base,
        type: "register",
        value: nullable(registerEntry<S>)(object.value),
      });
    case "count":
      return Object.freeze({ ...base, type: "count", value: integer(object.value, "count") });
    case "set":
      return Object.freeze({
        ...base,
        type: "set",
        value: FieldValue.decode<S>(object.value),
        present: boolean(object.present, "set change"),
      });
    case "map":
      return Object.freeze({
        ...base,
        type: "map",
        key: string(object.key, "map key"),
        value: nullable(mapEntry<S>)(object.value),
      });
    case "sequence":
      return Object.freeze({
        ...base,
        type: "sequence",
        left: nullable(element)(object.left),
        right: nullable(element)(object.right),
        removed: list(element, "removed elements")(object.removed),
        values: list(sequenceEntry<S>, "sequence values")(object.values),
      });
    case "text":
      return Object.freeze({
        ...base,
        type: "text",
        left: nullable(ScalarId.decode<S>)(object.left),
        right: nullable(ScalarId.decode<S>)(object.right),
        removed: list(ScalarId.decode<S>, "removed scalars")(object.removed),
        values: list(changedText<S>, "text values")(object.values),
      });
    case "textMark": {
      const markKey = string(object.key, "mark key");
      const entry = nullable(registerEntry<S>)(object.value);
      return Object.freeze({
        ...base,
        type: "textMark",
        key: markKey,
        scalarIds: list(ScalarId.decode<S>, "marked scalars")(object.scalarIds),
        value: entry === null ? null : Object.freeze({ key: markKey, ...entry }),
      });
    }
    case "tree":
      return Object.freeze({
        ...base,
        type: "tree",
        nodeId: Identity.decode<S, "node">(object.nodeId),
        previous: nullable(treeEntry<S>)(object.previous),
        value: nullable(treeEntry<S>)(object.value),
      });
    case "container":
      return Object.freeze({
        ...base,
        type: "container",
        state:
          object.state === "active" || object.state === "dormant"
            ? object.state
            : invalid("container state"),
      });
    default:
      return invalid("change");
  }
}

export const Changes = {
  decode<S>(input: unknown): binding.Page<binding.MaterializedChange<S>> {
    return page(change<S>)(input);
  },
};

const requests = <S>(): { [K in ContainerKind]: { [M in Method<K>]: Encoder<Args<S, K, M>> } } => {
  const common = { activity: empty };
  return {
    register: { get: empty, ...common },
    count: { get: empty, ...common },
    set: { has: (args) => ({ value: FieldValue.encode(args.value) }), list: paged, ...common },
    map: { get: (args) => ({ key: key(args.key) }), list: paged, ...common },
    sequence: {
      get: identified,
      list: placed,
      "position.capture": capture,
      ...common,
    },
    tree: {
      get: identified,
      list: (args) => ({
        parentNodeId: optionalToken(args.parentNodeId),
        paginationOpts: Pagination.encode(args.paginationOpts),
        position: optionalToken(args.position),
      }),
      "position.capture": (args) => ({
        ...capture(args),
        parentNodeId: optionalToken(args.parentNodeId),
      }),
      ...common,
    },
    text: {
      get: (args) => ({ id: ScalarId.encode(args.id) }),
      list: placed,
      "position.capture": capture,
      "mark.list": (args) => ({
        scalarId: selector(args.scalarId),
        paginationOpts: Pagination.encode(args.paginationOpts),
      }),
      ...common,
    },
  };
};

const results = <S>(): { [K in ContainerKind]: { [M in Method<K>]: Decoder<Result<S, K, M>> } } => {
  const shared = { activity };
  const position = { "position.capture": Identity.decode<S, never> };
  return {
    register: { get: nullable(registerEntry<S>), ...shared },
    count: { get: (input) => integer(input, "count"), ...shared },
    set: {
      has: (input) => boolean(input, "membership"),
      list: page(FieldValue.decode<S>),
      ...shared,
    },
    map: { get: nullable(mapEntry<S>), list: page(mapEntry<S>), ...shared },
    sequence: {
      get: nullable(sequenceEntry<S>),
      list: page(sequenceEntry<S>),
      ...position,
      ...shared,
    },
    tree: {
      get: nullable(treeEntry<S>),
      list: page(treeEntry<S>),
      ...position,
      ...shared,
    },
    text: {
      get: nullable(textScalar<S>),
      list: page(textRun<S>),
      ...position,
      "mark.list": page(textMark<S>),
      ...shared,
    },
  };
};

/** One read as the native reader takes it: the address, the method, and its encoded arguments. */
export const Request = {
  encode<S, K extends ContainerKind, M extends Method<K>>(request: Request<S, K, M>): Json {
    const { address, method, args } = request;
    return {
      address: {
        kind: address.kind,
        ref:
          address.ref === null
            ? null
            : { id: Identity.encode(address.ref.id), kind: address.ref.kind },
      },
      method,
      args: requests<S>()[address.kind][method](args),
    };
  },
};

export const Result = {
  decode<S, K extends ContainerKind, M extends Method<K>>(
    request: Request<S, K, M>,
    input: unknown,
  ): Result<S, K, M> {
    return results<S>()[request.address.kind][request.method](input);
  },
};
