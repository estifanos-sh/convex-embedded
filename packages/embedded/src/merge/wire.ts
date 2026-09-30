import type {
  CellEntry,
  ContainerRef,
  ElementId,
  FieldValue,
  Identity,
  MapEntry,
  NodeId,
  OperationId,
  Page,
  PaginationOpts,
  Position,
  ScalarId,
  ScalarRun,
  ScalarSelector,
  SequenceEntry,
  SetEntry,
  TextRun,
  TreeEntry,
} from "./binding";
import { type ContainerKind, containerKind } from "./operation";
import { compareBytes } from "./identity";
import { base64, unbase64 } from "../lib/base64";
import { record } from "../lib/record";
import { EmbeddedInvalidArgumentError } from "../lib/error";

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
type Paged = { paginationOpts: PaginationOpts };
type Placed<S, K extends "sequence" | "text" | "tree"> = { position?: Position<S, K> };
type Capture = { index: bigint; affinity: "left" | "right" };
type Locate = { index: bigint };
type Range<S, K extends "sequence" | "text"> = {
  from: Position<S, K>;
  to: Position<S, K>;
};
type TextScalar<S> = { id: ScalarId<S>; value: string };
type TextMark<S> = {
  key: string;
  operationId: OperationId<S>;
  value: FieldValue<S>;
};
type Value<S> = FieldValue<S>;
/** One operation of the field; a mark names the scalar its disposition is decided on. */

interface Kinds<S> {
  cell: {
    get: Read<Empty, CellEntry<S, Value<S>> | null>;
  };
  count: { get: Read<Empty, bigint> };
  set: {
    get: Read<{ value: Value<S> }, SetEntry<S, Value<S>> | null>;
    has: Read<{ value: Value<S> }, boolean>;
    list: Read<Paged, Page<Value<S>>>;
  };
  map: {
    get: Read<{ key: string }, MapEntry<S, Value<S>> | null>;
    list: Read<Paged, Page<MapEntry<S, Value<S>>>>;
  };
  sequence: {
    get: Read<{ id: ElementId<S> }, SequenceEntry<S, Value<S>> | null>;
    list: Read<Paged & Placed<S, "sequence">, Page<SequenceEntry<S, Value<S>>>>;
    "position.capture": Read<Capture, Position<S, "sequence">>;
    locate: Read<Locate, SequenceEntry<S, Value<S>> | null>;
    range: Read<Range<S, "sequence">, readonly Identity<S, "position:sequence">[]>;
  };
  tree: {
    get: Read<{ id: NodeId<S> }, TreeEntry<S, Value<S>> | null>;
    list: Read<
      { parentNodeId: NodeId<S> | null } & Paged & Placed<S, "tree">,
      Page<TreeEntry<S, Value<S>>>
    >;
    "position.capture": Read<Capture & { parentNodeId: NodeId<S> | null }, Position<S, "tree">>;
  };
  text: {
    get: Read<{ id: ScalarId<S> }, TextScalar<S> | null>;
    list: Read<Paged & Placed<S, "text">, Page<TextRun<S>>>;
    "position.capture": Read<Capture, Position<S, "text">>;
    locate: Read<Locate, TextScalar<S> | null>;
    "mark.list": Read<{ scalarId: ScalarSelector<S> } & Paged, Page<TextMark<S>>>;
    range: Read<Range<S, "text">, readonly ScalarId<S>[]>;
  };
}
type Methods<S, K extends ContainerKind> = Kinds<S>[K];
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
type Decoder<T> = (value: unknown) => T;

const invalid = (what: string): never => {
  throw new EmbeddedInvalidArgumentError(`Invalid ${what}`);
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
// Identity bytes travel as base64 text: a page of a document names thousands of identities, and
// an array of numbers costs three characters a byte and a number parse each.
const bytes = (input: unknown, what: string): ArrayBuffer =>
  typeof input === "string"
    ? unbase64(input).buffer
    : input instanceof Uint8Array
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
  <T>(decode: Decoder<T>): Decoder<Page<T>> =>
  (input) => {
    const object = fields(input, "page");
    return Object.freeze({
      page: list(decode, "page")(object.page),
      isDone: boolean(object.isDone, "page"),
      continueCursor: string(object.continueCursor, "page cursor"),
    });
  };

/** An application identity: opaque bytes and their key, which travel together or not at all. */
export function decodeIdentity<S, K>(input: unknown): Identity<S, K> {
  const object = fields(input, "causal identity");
  return Object.freeze({
    bytes: bytes(object.bytes, "causal identity"),
    key: string(object.key, "causal identity"),
  });
}

/** Anything shaped otherwise is refused here, before it reaches the reader. */
export function encodeIdentity(value: unknown): { bytes: number[]; key: string } {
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
}

export function pagination(value: unknown): { numItems: number; cursor: string | null } {
  const { numItems, cursor } = fields(value, "paginationOpts");
  if (
    typeof numItems !== "number" ||
    !Number.isSafeInteger(numItems) ||
    numItems < 1 ||
    numItems > 64 ||
    (cursor !== null &&
      (typeof cursor !== "string" || new TextEncoder().encode(cursor).length > 256))
  )
    return invalid("paginationOpts");
  return { numItems, cursor };
}

const selector = (
  value: unknown,
): { operationId: { bytes: number[]; key: string }; scalarOffset: number } => {
  const object = fields(value, "scalar selector");
  const offset = object.scalarOffset;
  if (typeof offset !== "number" || !Number.isSafeInteger(offset) || offset < 0 || offset > 32767)
    return invalid("scalar offset");
  return { operationId: encodeIdentity(object.operationId), scalarOffset: offset };
};

export function scalarId<S>(input: unknown): ScalarId<S> {
  const object = fields(input, "scalar identity");
  const offset = object.scalarOffset;
  return Object.freeze({
    bytes: bytes(object.bytes, "scalar identity"),
    key: string(object.key, "scalar identity"),
    operationId: decodeIdentity<S, "operation">(object.operationId),
    scalarOffset:
      typeof offset === "number" && Number.isSafeInteger(offset) && offset >= 0 && offset <= 32767
        ? offset
        : invalid("scalar offset"),
  });
}

const scalarRun = <S>(input: unknown): ScalarRun<S> => {
  const object = fields(input, "scalar run");
  const { scalarOffset: offset, count } = object;
  if (
    typeof offset !== "number" ||
    !Number.isSafeInteger(offset) ||
    offset < 0 ||
    typeof count !== "number" ||
    !Number.isSafeInteger(count) ||
    count <= 0 ||
    offset + count > 0x8000
  )
    return invalid("scalar run");
  return Object.freeze({
    operationId: decodeIdentity<S, "operation">(object.operationId),
    scalarOffset: offset,
    count,
  });
};

/** The container reference an object field value is, or `undefined` for a plain object. */
const containerRef = (input: {
  readonly [key: string]: unknown;
}): ContainerRef<unknown> | undefined => {
  if (Object.keys(input).length !== 2) return undefined;
  const kind = containerKind(input.kind);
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

const kind = (input: unknown): ContainerKind => containerKind(input) ?? invalid("container kind");

/** A field value: tagged on the wire, with exact integers and float bits. */
export function decodeFieldValue<S>(input: unknown): Value<S> {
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
      return Object.freeze({ id: decodeIdentity<S, never>(object.id), kind: kind(object.kind) });
    case "array":
      return list((item) => decodeFieldValue<S>(item), "array value")(object.items);
    case "object":
      return Object.freeze(
        Object.fromEntries(
          array(object.entries, "object value").map((entry) => {
            const item = fields(entry, "object entry");
            return [string(item.key, "object key"), decodeFieldValue<S>(item.value)];
          }),
        ),
      );
    default:
      return invalid("field value");
  }
}

/** The input is checked structurally, so a caller outside the TypeScript contract is refused. */
export function encodeFieldValue(input: unknown): Json {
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
  if (Array.isArray(input))
    return { type: "array", items: input.map((item) => encodeFieldValue(item)) };
  const object = fields(input, "field value");
  const ref = containerRef(object);
  if (ref !== undefined) return { type: "container", id: encodeIdentity(ref.id), kind: ref.kind };
  return {
    type: "object",
    entries: Object.entries(object)
      .sort(([a], [b]) => compareBytes(new TextEncoder().encode(a), new TextEncoder().encode(b)))
      .map(([name, item]) => ({ key: name, value: encodeFieldValue(item) })),
  };
}

const cellEntry = <S>(input: unknown): CellEntry<S, Value<S>> => {
  const object = fields(input, "cell entry");
  return Object.freeze({
    operationId: decodeIdentity<S, "operation">(object.operationId),
    value: decodeFieldValue<S>(object.value),
  });
};
const mapEntry = <S>(input: unknown): MapEntry<S, Value<S>> => {
  const object = fields(input, "map entry");
  return Object.freeze({
    key: string(object.key, "map key"),
    operationId: decodeIdentity<S, "operation">(object.operationId),
    value: decodeFieldValue<S>(object.value),
  });
};
const sequenceEntry = <S>(input: unknown): SequenceEntry<S, Value<S>> => {
  const object = fields(input, "sequence entry");
  return Object.freeze({
    id: decodeIdentity<S, "element">(object.id),
    positionId: decodeIdentity<S, "position:sequence">(object.positionId),
    value: decodeFieldValue<S>(object.value),
  });
};
const treeEntry = <S>(input: unknown): TreeEntry<S, Value<S>> => {
  const object = fields(input, "tree entry");
  return Object.freeze({
    id: decodeIdentity<S, "node">(object.id),
    parentNodeId: nullable((id) => decodeIdentity<S, "node">(id))(object.parentNodeId),
    positionId: decodeIdentity<S, "position:tree">(object.positionId),
    value: decodeFieldValue<S>(object.value),
  });
};
const textScalar = <S>(input: unknown): TextScalar<S> => {
  const object = fields(input, "text scalar");
  return Object.freeze({ id: scalarId<S>(object.id), value: string(object.value, "text") });
};
const textMark = <S>(input: unknown): TextMark<S> => mapEntry<S>(input);
// The journal records a run's text and scalars; a materialized read also carries its marks.
const changedText = <S>(input: unknown): Omit<TextRun<S>, "marks"> => {
  const object = fields(input, "text run");
  return Object.freeze({
    text: string(object.text, "text"),
    scalars: list(scalarRun<S>, "scalar runs")(object.scalars),
  });
};
const textRun = <S>(input: unknown): TextRun<S> =>
  Object.freeze({
    ...changedText<S>(input),
    marks: list(textMark<S>, "text marks")(fields(input, "text run").marks),
  });

const results = <S>(): { [K in ContainerKind]: { [M in Method<K>]: Decoder<Result<S, K, M>> } } => {
  const position = { "position.capture": (id: unknown) => decodeIdentity<S, never>(id) };
  return {
    cell: { get: nullable(cellEntry<S>) },
    count: { get: (input) => integer(input, "count") },
    set: {
      get: nullable(cellEntry<S>),
      has: (input) => boolean(input, "membership"),
      list: page((value) => decodeFieldValue<S>(value)),
    },
    map: {
      get: nullable(mapEntry<S>),
      list: page(mapEntry<S>),
    },
    sequence: {
      get: nullable(sequenceEntry<S>),
      list: page(sequenceEntry<S>),
      locate: nullable(sequenceEntry<S>),
      range: list((input) => decodeIdentity<S, "position:sequence">(input), "range members"),
      ...position,
    },
    tree: {
      get: nullable(treeEntry<S>),
      list: page(treeEntry<S>),
      ...position,
    },
    text: {
      get: nullable(textScalar<S>),
      locate: nullable(textScalar<S>),
      list: page(textRun<S>),
      ...position,
      "mark.list": page(textMark<S>),
      range: list((input) => scalarId<S>(input), "range members"),
    },
  };
};

/**
 * One read argument toward the reader, encoded by what the argument is: each is the runtime check
 * behind its TypeScript brand, so a value from another field, epoch, or kind is refused here.
 */
const argument = (name: string, value: unknown): Json => {
  switch (name) {
    case "paginationOpts":
      return pagination(value);
    case "value":
      return encodeFieldValue(value);
    case "key":
      return string(value, "key");
    case "maximal":
      return boolean(value, "maximal");
    case "index":
      if (typeof value !== "bigint" || value < 0n || value > 0xffff_ffff_ffff_ffffn)
        throw new EmbeddedInvalidArgumentError(
          "Position requires a bigint gap and explicit affinity",
        );
      return value.toString();
    case "affinity":
      if (value !== "left" && value !== "right")
        throw new EmbeddedInvalidArgumentError(
          "Position requires a bigint gap and explicit affinity",
        );
      return value;
    case "scalarId":
      return selector(value);
    case "id":
      return record(value)?.scalarOffset === undefined
        ? encodeIdentity(value)
        : { ...encodeIdentity(value), ...selector(value) };
    case "from":
    case "to":
      return encodeIdentity(value);
    case "position":
    case "parentNodeId":
      return value === null ? null : encodeIdentity(value);
    default:
      return invalid("read argument");
  }
};

/** One read as the native reader takes it: the address, the method, and its encoded arguments. */
export function request<S, K extends ContainerKind, M extends Method<K>>(
  request: Request<S, K, M>,
): Json {
  const { address, method, args } = request;
  return {
    address: {
      kind: address.kind,
      ref:
        address.ref === null
          ? null
          : { id: encodeIdentity(address.ref.id), kind: address.ref.kind },
    },
    method,
    args: Object.fromEntries(
      Object.entries(fields(args, "read arguments")).flatMap(([name, value]) =>
        value === undefined ? [] : [[name, argument(name, value)]],
      ),
    ),
  };
}

export function result<S, K extends ContainerKind, M extends Method<K>>(
  request: Request<S, K, M>,
  input: unknown,
): Result<S, K, M> {
  return results<S>()[request.address.kind][request.method](input);
}
