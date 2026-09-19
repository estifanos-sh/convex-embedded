import type {
  ChangedContainer,
  ContainerRef,
  ElementId,
  FieldValue,
  GroupId,
  Identity,
  MapEntry,
  MaterializedChange,
  NodeId,
  OperationId,
  Page,
  PaginationOpts,
  Position,
  Refusal,
  RegisterEntry,
  ScalarId,
  ScalarSelector,
  SequenceEntry,
  TreeEntry,
} from "./binding";
import { CONTAINER_KINDS, type ContainerKind } from "./operation";
import { compareBytes } from "./identity";
import { base64, unbase64 } from "../lib/base64";

/**
 * The materialized-read wire: what a bound field asks its backend and what comes back. Every
 * method is named here with its argument and result shape; the tables below carry the argument
 * encoder toward the native reader and the result decoder back, so nothing crosses this boundary
 * untyped.
 */
interface Read<Args, Result> {
  readonly args: Args;
  readonly result: Result;
}
type Empty = Record<never, never>;
type Paged = { paginationOpts: PaginationOpts };
type Placed<S, K extends "sequence" | "text" | "tree"> = { position?: Position<S, K> };
type Capture = { index: bigint; affinity: "left" | "right" };
type Activity = "active" | "dormant" | null;
type TextScalar<S> = { id: ScalarId<S>; value: string };
type TextRun<S> = { text: string; scalarIds: readonly ScalarId<S>[] };
type TextMark<S> = { key: string; operationId: OperationId<S>; value: FieldValue<S> };
type TreePlacement<S> = { parentNodeId: NodeId<S> | null; index: bigint };
type Visibility<S> = { id: GroupId<S>; visible: boolean };

interface Kinds<S> {
  register: { get: Read<Empty, RegisterEntry<S, FieldValue<S>> | null> };
  count: { get: Read<Empty, bigint> };
  set: {
    has: Read<{ value: FieldValue<S> }, boolean>;
    list: Read<Paged, Page<FieldValue<S>>>;
  };
  map: {
    get: Read<{ key: string }, MapEntry<S, FieldValue<S>> | null>;
    list: Read<Paged, Page<MapEntry<S, FieldValue<S>>>>;
  };
  sequence: {
    get: Read<{ id: ElementId<S> }, SequenceEntry<S, FieldValue<S>> | null>;
    list: Read<Paged & Placed<S, "sequence">, Page<SequenceEntry<S, FieldValue<S>>>>;
    "position.capture": Read<Capture, Position<S, "sequence">>;
    "position.locate": Read<{ position: Position<S, "sequence"> }, bigint>;
  };
  tree: {
    get: Read<{ id: NodeId<S> }, TreeEntry<S, FieldValue<S>> | null>;
    list: Read<
      { parentNodeId: NodeId<S> | null } & Paged & Placed<S, "tree">,
      Page<TreeEntry<S, FieldValue<S>>>
    >;
    "position.capture": Read<Capture & { parentNodeId: NodeId<S> | null }, Position<S, "tree">>;
    "position.locate": Read<{ position: Position<S, "tree"> }, TreePlacement<S>>;
  };
  text: {
    get: Read<{ id: ScalarId<S> }, TextScalar<S> | null>;
    list: Read<Paged & Placed<S, "text">, Page<TextRun<S>>>;
    "position.capture": Read<Capture, Position<S, "text">>;
    "position.locate": Read<{ position: Position<S, "text"> }, bigint>;
    "mark.get": Read<{ scalarId: ScalarSelector<S>; key: string }, TextMark<S> | null>;
    "mark.list": Read<{ scalarId: ScalarSelector<S> } & Paged, Page<TextMark<S>>>;
  };
}
interface Common<S> {
  activity: Read<Empty, Activity>;
  "visibility.get": Read<{ id: GroupId<S> }, Visibility<S> | null>;
}
type Methods<S, K extends ContainerKind> = Kinds<S>[K] & Common<S>;
export type Method<K extends ContainerKind> = keyof Methods<unknown, K> & string;
export type Args<S, K extends ContainerKind, M extends Method<K>> =
  Methods<S, K>[M] extends Read<infer A, unknown> ? A : never;
export type Result<S, K extends ContainerKind, M extends Method<K>> =
  Methods<S, K>[M] extends Read<unknown, infer R> ? R : never;
export interface Address<S, K extends ContainerKind = ContainerKind> {
  readonly kind: K;
  readonly ref: ContainerRef<S, K> | null;
}
export interface Request<S, K extends ContainerKind, M extends Method<K>> {
  readonly address: Address<S, K>;
  readonly method: M;
  readonly args: Args<S, K, M>;
}

type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type Token = Identity<unknown, unknown>;
type Encoder<A> = (args: A) => Json;
type Decoder<T> = (value: unknown) => T;

const invalid = (what: string): never => {
  throw new Error(`Invalid ${what}`);
};
// The one untyped step: a parsed JSON object is indexable by any key, and every field read from
// it goes through a decoder below.
const record = (input: unknown, what: string): { readonly [key: string]: unknown } =>
  input !== null && typeof input === "object" && !Array.isArray(input)
    ? (input as { readonly [key: string]: unknown })
    : invalid(what);

// Application input toward the wire: each encoder is the runtime check behind the TypeScript
// brand, so a value from another field, epoch, or kind is refused before it reaches the reader.

/** The causal identity an application value is, or `undefined`. */
export function identityOf(value: unknown): Token | undefined {
  if (value === null || typeof value !== "object" || !("bytes" in value && "key" in value))
    return undefined;
  return value.bytes instanceof ArrayBuffer && typeof value.key === "string"
    ? { bytes: value.bytes, key: value.key }
    : undefined;
}
export const token = (value: Token): { bytes: number[]; key: string } => {
  const id = identityOf(value) ?? invalid("causal identity");
  return { bytes: [...new Uint8Array(id.bytes)], key: id.key };
};
const optionalToken = (value: Token | null | undefined): Json =>
  value === null || value === undefined ? null : token(value);
export const pagination = (value: PaginationOpts): { numItems: number; cursor: string | null } => {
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
};
const selector = (
  value: ScalarSelector<unknown>,
): { operationId: { bytes: number[]; key: string }; scalarOffset: number } => {
  if (
    !value ||
    !Number.isSafeInteger(value.scalarOffset) ||
    value.scalarOffset < 0 ||
    value.scalarOffset > 32767
  )
    invalid("scalar offset");
  return { operationId: token(value.operationId), scalarOffset: value.scalarOffset };
};
const scalar = (value: ScalarId<unknown>): Json => ({ ...token(value), ...selector(value) });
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
const paged = (args: Paged): Json => ({ paginationOpts: pagination(args.paginationOpts) });
const placed = (args: Paged & Placed<unknown, "sequence" | "text" | "tree">): Json => ({
  paginationOpts: pagination(args.paginationOpts),
  position: optionalToken(args.position),
});
const empty = (): Json => ({});
const identified = (args: { id: Token }): Json => ({ id: token(args.id) });
const positioned = (args: { position: Token }): Json => ({ position: token(args.position) });

/**
 * A field value as the native reader reads it: tagged, with exact integers and float bits. The
 * input is checked structurally, so a caller outside the TypeScript contract is refused here.
 */
function value(input: unknown): Json {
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
  if (input instanceof ArrayBuffer) return { type: "bytes", base64: base64(new Uint8Array(input)) };
  if (Array.isArray(input)) return { type: "array", items: input.map(value) };
  const object = record(input, "field value");
  const ref = containerRef(object);
  if (ref !== undefined) return { type: "container", id: token(ref.id), kind: ref.kind };
  return {
    type: "object",
    entries: Object.entries(object)
      .sort(([a], [b]) => compareBytes(new TextEncoder().encode(a), new TextEncoder().encode(b)))
      .map(([name, item]) => ({ key: name, value: value(item) })),
  };
}
/** The container reference an object field value is, or `undefined` for a plain object. */
function containerRef(input: {
  readonly [key: string]: unknown;
}): ContainerRef<unknown> | undefined {
  if (Object.keys(input).length !== 2) return undefined;
  const kind = containerKind(input.kind);
  const id = identityOf(input.id);
  return kind === undefined || id === undefined
    ? undefined
    : { id: { bytes: id.bytes, key: id.key }, kind };
}
const containerKind = (input: unknown): ContainerKind | undefined =>
  CONTAINER_KINDS.find((kind) => kind === input);

export function address<S>(input: Address<S>): Json {
  return {
    kind: input.kind,
    ref: input.ref === null ? null : { id: token(input.ref.id), kind: input.ref.kind },
  };
}
export function requests<S>(): {
  [K in ContainerKind]: { [M in Method<K>]: Encoder<Args<S, K, M>> };
} {
  const common = { activity: empty, "visibility.get": identified };
  return {
    register: { get: empty, ...common },
    count: { get: empty, ...common },
    set: { has: (args) => ({ value: value(args.value) }), list: paged, ...common },
    map: { get: (args) => ({ key: key(args.key) }), list: paged, ...common },
    sequence: {
      get: identified,
      list: placed,
      "position.capture": capture,
      "position.locate": positioned,
      ...common,
    },
    tree: {
      get: identified,
      list: (args) => ({
        parentNodeId: optionalToken(args.parentNodeId),
        paginationOpts: pagination(args.paginationOpts),
        position: optionalToken(args.position),
      }),
      "position.capture": (args) => ({
        ...capture(args),
        parentNodeId: optionalToken(args.parentNodeId),
      }),
      "position.locate": positioned,
      ...common,
    },
    text: {
      get: (args) => ({ id: scalar(args.id) }),
      list: placed,
      "position.capture": capture,
      "position.locate": positioned,
      "mark.get": (args) => ({ scalarId: selector(args.scalarId), key: key(args.key) }),
      "mark.list": (args) => ({
        scalarId: selector(args.scalarId),
        paginationOpts: pagination(args.paginationOpts),
      }),
      ...common,
    },
  };
}

// The wire back: JSON from the native reader, decoded into the binding's frozen values.

const string = (input: unknown, what = "string"): string =>
  typeof input === "string" ? input : invalid(what);
const boolean = (input: unknown, what = "boolean"): boolean =>
  typeof input === "boolean" ? input : invalid(what);
const integer = (input: unknown, what = "integer"): bigint =>
  typeof input === "string" && /^-?\d+$/.test(input) ? BigInt(input) : invalid(what);
const bytes = (input: unknown, what: string): ArrayBuffer =>
  input instanceof Uint8Array
    ? Uint8Array.from(input).buffer
    : Uint8Array.from(array(input, what), (b) =>
        typeof b === "number" && Number.isInteger(b) && b >= 0 && b <= 255 ? b : invalid(what),
      ).buffer;
const array = (input: unknown, what: string): unknown[] =>
  Array.isArray(input) ? input : invalid(what);
const nullable =
  <T>(decode: Decoder<T>): Decoder<T | null> =>
  (input) =>
    input === null || input === undefined ? null : decode(input);
const list =
  <T>(decode: Decoder<T>, what: string): Decoder<readonly T[]> =>
  (input) =>
    Object.freeze(array(input, what).map(decode));
const page =
  <T>(decode: Decoder<T>): Decoder<Page<T>> =>
  (input) => {
    const object = record(input, "page");
    return Object.freeze({
      page: list(decode, "page")(object.page),
      isDone: boolean(object.isDone, "page"),
      continueCursor: string(object.continueCursor, "page cursor"),
    });
  };

export function identity<S, K>(input: unknown): Identity<S, K> {
  const object = record(input, "causal identity");
  return Object.freeze({
    bytes: bytes(object.bytes, "causal identity"),
    key: string(object.key, "causal identity"),
  });
}
const scalarId = <S>(input: unknown): ScalarId<S> => {
  const object = record(input, "scalar identity");
  const offset = object.scalarOffset;
  return Object.freeze({
    bytes: bytes(object.bytes, "scalar identity"),
    key: string(object.key, "scalar identity"),
    operationId: identity<S, "operation">(object.operationId),
    scalarOffset:
      typeof offset === "number" && Number.isSafeInteger(offset) && offset >= 0 && offset <= 32767
        ? offset
        : invalid("scalar offset"),
  });
};
const kind = (input: unknown): ContainerKind => containerKind(input) ?? invalid("container kind");

function fieldValue<S>(input: unknown): FieldValue<S> {
  const object = record(input, "field value");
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
      return Object.freeze({ id: identity<S, never>(object.id), kind: kind(object.kind) });
    case "array":
      return list(fieldValue<S>, "array value")(object.items);
    case "object":
      return Object.freeze(
        Object.fromEntries(
          array(object.entries, "object value").map((entry) => {
            const item = record(entry, "object entry");
            return [string(item.key, "object key"), fieldValue<S>(item.value)];
          }),
        ),
      );
    default:
      return invalid("field value");
  }
}

const registerEntry = <S>(input: unknown): RegisterEntry<S, FieldValue<S>> => {
  const object = record(input, "register entry");
  return Object.freeze({
    operationId: identity<S, "operation">(object.operationId),
    value: fieldValue<S>(object.value),
  });
};
const mapEntry = <S>(input: unknown): MapEntry<S, FieldValue<S>> => {
  const object = record(input, "map entry");
  return Object.freeze({
    key: string(object.key, "map key"),
    operationId: identity<S, "operation">(object.operationId),
    value: fieldValue<S>(object.value),
  });
};
const sequenceEntry = <S>(input: unknown): SequenceEntry<S, FieldValue<S>> => {
  const object = record(input, "sequence entry");
  return Object.freeze({
    id: identity<S, "element">(object.id),
    positionId: identity<S, "position:sequence">(object.positionId),
    value: fieldValue<S>(object.value),
  });
};
const treeEntry = <S>(input: unknown): TreeEntry<S, FieldValue<S>> => {
  const object = record(input, "tree entry");
  return Object.freeze({
    id: identity<S, "node">(object.id),
    parentNodeId: nullable(identity<S, "node">)(object.parentNodeId),
    positionId: identity<S, "position:tree">(object.positionId),
    value: fieldValue<S>(object.value),
  });
};
const textScalar = <S>(input: unknown): TextScalar<S> => {
  const object = record(input, "text scalar");
  return Object.freeze({ id: scalarId<S>(object.id), value: string(object.value, "text") });
};
const textRun = <S>(input: unknown): TextRun<S> => {
  const object = record(input, "text run");
  return Object.freeze({
    text: string(object.text, "text"),
    scalarIds: list(scalarId<S>, "scalar identities")(object.scalarIds),
  });
};
const textMark = <S>(input: unknown): TextMark<S> => mapEntry<S>(input);
const activity = (input: unknown): Activity =>
  input === null || input === "active" || input === "dormant" ? input : invalid("activity");
const visibility = <S>(input: unknown): Visibility<S> => {
  const object = record(input, "group visibility");
  return Object.freeze({
    id: identity<S, "group">(object.id),
    visible: boolean(object.visible, "group visibility"),
  });
};
const treePlacement = <S>(input: unknown): TreePlacement<S> => {
  const object = record(input, "tree placement");
  return Object.freeze({
    parentNodeId: nullable(identity<S, "node">)(object.parentNodeId),
    index: integer(object.index, "placement index"),
  });
};
const REJECTIONS: readonly Refusal<unknown>["code"][] = [
  "identityConflict",
  "staleEpoch",
  "limitExceeded",
  "dependencyRejected",
  "dependencyExcluded",
  "invalidGroup",
  "bundleRejected",
];
/** A failure cause as a listener may keep it: a bounded message and an optional code. */
export function cause(input: unknown): { code?: string; message: string } {
  const object = record(input, "cause");
  const message = string(object.message, "cause message");
  return Object.freeze({
    message: Array.from(message).slice(0, 512).join(""),
    ...(object.code === undefined ? {} : { code: string(object.code, "cause code") }),
  });
}
export function refusal<S>(input: unknown): Refusal<S> {
  const object = record(input, "refusal");
  return Object.freeze({
    id: identity<S, "group">(object.id),
    code:
      REJECTIONS.find((candidate) => candidate === object.code) ?? invalid("refusal disposition"),
    cause: cause(object.cause),
  });
}
const changedContainer = <S>(input: unknown): ChangedContainer<S> => {
  const object = record(input, "changed container");
  const containerKind = kind(object.kind);
  const ref = nullable(identity<S, never>)(object.ref);
  return Object.freeze({
    kind: containerKind,
    ref: ref === null ? null : Object.freeze({ id: ref, kind: containerKind }),
  });
};
const origin = <S>(input: unknown): MaterializedChange<S>["origin"] => {
  const object = record(input, "change origin");
  switch (object.type) {
    case "authoring":
    case "import": {
      const groupId = identity<S, "group">(object.groupId);
      if (object.groupKind === "ordinary")
        return Object.freeze({ type: object.type, groupId, groupKind: "ordinary" });
      if (object.groupKind !== "visibility") invalid("change origin");
      return Object.freeze({
        type: object.type,
        groupId,
        groupKind: "visibility",
        targetGroupId: identity<S, "group">(object.targetGroupId),
        visible: boolean(object.visible, "change origin"),
      });
    }
    case "recovery":
      if (object.action !== "refusalRemove") invalid("change origin");
      return Object.freeze({
        type: "recovery",
        groupId: identity<S, "group">(object.groupId),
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
export const changes = <S>(input: unknown): Page<MaterializedChange<S>> => page(change<S>)(input);
export const refusals = <S>(input: unknown): Page<Refusal<S>> => page(refusal<S>)(input);
function change<S>(input: unknown): MaterializedChange<S> {
  const object = record(input, "change");
  const base = {
    version: integer(object.version, "change version"),
    isLast: boolean(object.isLast, "change"),
    origin: origin<S>(object.origin),
    container: changedContainer<S>(object.container),
    owners: list(changedContainer<S>, "change owners")(object.owners),
  };
  const element = identity<S, "element">;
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
        value: fieldValue<S>(object.value),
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
        left: nullable(scalarId<S>)(object.left),
        right: nullable(scalarId<S>)(object.right),
        removed: list(scalarId<S>, "removed scalars")(object.removed),
        values: list(textRun<S>, "text values")(object.values),
      });
    case "textMark": {
      const markKey = string(object.key, "mark key");
      const entry = nullable(registerEntry<S>)(object.value);
      return Object.freeze({
        ...base,
        type: "textMark",
        key: markKey,
        scalarIds: list(scalarId<S>, "marked scalars")(object.scalarIds),
        value: entry === null ? null : Object.freeze({ key: markKey, ...entry }),
      });
    }
    case "tree":
      return Object.freeze({
        ...base,
        type: "tree",
        nodeId: identity<S, "node">(object.nodeId),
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

export function results<S>(): {
  [K in ContainerKind]: { [M in Method<K>]: Decoder<Result<S, K, M>> };
} {
  const shared = { activity, "visibility.get": nullable(visibility<S>) };
  const position = {
    "position.capture": identity<S, never>,
    "position.locate": (input: unknown) => integer(input, "located position"),
  };
  return {
    register: { get: nullable(registerEntry<S>), ...shared },
    count: { get: (input) => integer(input, "count"), ...shared },
    set: {
      has: (input) => boolean(input, "membership"),
      list: page(fieldValue<S>),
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
      "position.capture": identity<S, never>,
      "position.locate": treePlacement<S>,
      ...shared,
    },
    text: {
      get: nullable(textScalar<S>),
      list: page(textRun<S>),
      ...position,
      "mark.get": nullable(textMark<S>),
      "mark.list": page(textMark<S>),
      ...shared,
    },
  };
}
