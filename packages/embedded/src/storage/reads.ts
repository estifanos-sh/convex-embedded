import type {
  FieldValue,
  Identity,
  MapEntry,
  Page,
  ScalarId,
  SequenceEntry,
  TreeEntry,
} from "../merge/binding";
import type { ContainerKind } from "../merge/operation";
import { pagination, type Method, type Request, type Result } from "../merge/wire";
import { unbase64 } from "../lib/base64";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { record } from "../lib/record";
import type * as Call from "./call";

type Value<S> = FieldValue<S>;
type Decoder<T> = (answer: Call.ReadAnswer) => T;

const invalid = (what: string): never => {
  throw new EmbeddedInvalidArgumentError(`Invalid ${what}`);
};
const fields = (input: unknown, what: string): Record<string, unknown> =>
  record(input) ?? invalid(what);

/** An application identity: opaque bytes and their key, which travel together or not at all. */
function identity<S, K>(token: Call.Token): Identity<S, K> {
  return Object.freeze({ bytes: Uint8Array.from(token.bytes).buffer, key: token.key });
}

/** An application identity toward the reader; anything shaped otherwise is refused here. */
function token(value: unknown): Call.Token {
  if (
    value === null ||
    typeof value !== "object" ||
    !("bytes" in value && "key" in value) ||
    !(value.bytes instanceof ArrayBuffer) ||
    typeof value.key !== "string"
  ) {
    return invalid("causal identity");
  }
  return { bytes: new Uint8Array(value.bytes), key: value.key };
}

/** A page bound as the reader takes it: it answers at most a page whatever is asked. */
function page(value: unknown): Call.MergePagination {
  const { numItems, cursor } = pagination(value);
  return { numItems: Math.min(numItems, 0xffff_ffff), ...(cursor === null ? {} : { cursor }) };
}

/** A field value: exact integers and float bits, and each published container as its reference. */
function fieldValue<S>(value: Call.MergeValue): Value<S> {
  switch (value.type) {
    case "null":
      return null;
    case "boolean":
    case "string":
      return value.value;
    case "integer":
      return BigInt(value.value);
    case "float": {
      if (!/^[0-9a-f]{16}$/.test(value.bits)) invalid("float value");
      const view = new DataView(new ArrayBuffer(8));
      view.setBigUint64(0, BigInt(`0x${value.bits}`));
      return view.getFloat64(0);
    }
    case "bytes":
      return unbase64(value.base64).buffer;
    case "container":
      return Object.freeze({ id: identity<S, never>(value.id), kind: value.kind });
    case "array":
      return Object.freeze(value.items.map((item) => fieldValue<S>(item)));
    case "object":
      return Object.freeze(
        Object.fromEntries(value.entries.map((entry) => [entry.key, fieldValue<S>(entry.value)])),
      );
  }
}

const listed = <T, R>(
  items: readonly T[],
  isDone: boolean,
  continueCursor: string,
  decode: (item: T) => R,
): Page<R> => Object.freeze({ page: Object.freeze(items.map(decode)), isDone, continueCursor });

const scalar = <S>(id: Call.ScalarId): ScalarId<S> =>
  Object.freeze({
    bytes: Uint8Array.from(id.bytes).buffer,
    key: id.key,
    operationId: identity<S, "operation">(id.operationId),
    scalarOffset: id.scalarOffset,
  });

/** One read as the native reader takes it: the address, the method, and its arguments. */
export function request<S, K extends ContainerKind, M extends Method<K>>(
  request: Request<S, K, M>,
): Call.MergeRead {
  const { address, method } = request;
  const args = fields(request.args, "read arguments");
  const ref =
    address.ref === null ? {} : { ref: { id: token(address.ref.id), kind: address.ref.kind } };
  const named = (names: readonly string[]): void => {
    if (Object.entries(args).some(([name, value]) => value !== undefined && !names.includes(name)))
      invalid("read argument");
  };
  if (method === "locate" || method === "carried") {
    named(["index"]);
    const index = args.index;
    if (typeof index !== "bigint" || index < 0n || index > 0xffff_ffff_ffff_ffffn)
      throw new EmbeddedInvalidArgumentError(
        "Position requires a bigint gap and explicit affinity",
      );
    return { method: method === "locate" ? "locate" : "carried", ...ref, index: index.toString() };
  }
  if (address.kind === "tree") {
    named(["parentNodeId", "paginationOpts"]);
    const parent = args.parentNodeId;
    return {
      method: "treeList",
      ...ref,
      ...(parent === null || parent === undefined ? {} : { parentNodeId: token(parent) }),
      pagination: page(args.paginationOpts),
    };
  }
  named(["paginationOpts"]);
  return { method: "list", kind: address.kind, ...ref, pagination: page(args.paginationOpts) };
}

const mapEntry = <S>(entry: Call.MapEntry): MapEntry<S, Value<S>> =>
  Object.freeze({
    key: entry.key,
    operationId: identity<S, "operation">(entry.operationId),
    value: fieldValue<S>(entry.value),
  });
const sequenceEntry = <S>(entry: Call.SequenceEntry): SequenceEntry<S, Value<S>> =>
  Object.freeze({
    id: identity<S, "element">(entry.id),
    positionId: identity<S, "position:sequence">(entry.positionId),
    value: fieldValue<S>(entry.value),
  });
const treeEntry = <S>(entry: Call.TreeEntry): TreeEntry<S, Value<S>> =>
  Object.freeze({
    id: identity<S, "node">(entry.id),
    parentNodeId: entry.parentNodeId === undefined ? null : identity<S, "node">(entry.parentNodeId),
    positionId: identity<S, "position:tree">(entry.positionId),
    value: fieldValue<S>(entry.value),
  });

const results = <S>(): {
  [K in ContainerKind]: { [M in Method<K>]: Decoder<Result<S, K, M>> };
} => ({
  cell: {},
  count: {},
  set: {},
  map: {
    list: (answer) =>
      answer.kind === "map"
        ? listed(answer.page, answer.isDone, answer.continueCursor, mapEntry<S>)
        : invalid("read answer"),
  },
  sequence: {
    list: (answer) =>
      answer.kind === "sequence"
        ? listed(answer.page, answer.isDone, answer.continueCursor, sequenceEntry<S>)
        : invalid("read answer"),
  },
  tree: {
    list: (answer) =>
      answer.kind === "tree"
        ? listed(answer.page, answer.isDone, answer.continueCursor, treeEntry<S>)
        : invalid("read answer"),
  },
  text: {
    locate: (answer) =>
      answer.kind !== "scalar"
        ? invalid("read answer")
        : answer.scalar === undefined
          ? null
          : Object.freeze({ id: scalar<S>(answer.scalar.id), value: answer.scalar.value }),
    carried: (answer) =>
      answer.kind === "keys" ? Object.freeze([...answer.keys]) : invalid("read answer"),
  },
});

/** What the reader answered `request`, as the application reads it. */
export function result<S, K extends ContainerKind, M extends Method<K>>(
  request: Request<S, K, M>,
  answer: Call.ReadAnswer,
): Result<S, K, M> {
  return results<S>()[request.address.kind][request.method](answer);
}
