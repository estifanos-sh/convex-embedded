import type {
  ContainerRef,
  FieldValue,
  MapEntry,
  NodeId,
  Page,
  PaginationOpts,
  ScalarId,
  SequenceEntry,
  TreeEntry,
} from "./binding";
import type { ContainerKind } from "./operation";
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
type Locate = { index: bigint };
type TextScalar<S> = { id: ScalarId<S>; value: string };
type Value<S> = FieldValue<S>;

/**
 * The reads an edit makes of its device's field: the base a document diff reads, a locate, and
 * the mark keys a window carries over an insertion.
 */
interface Kinds<S> {
  cell: Empty;
  count: Empty;
  set: Empty;
  map: {
    list: Read<Paged, Page<MapEntry<S, Value<S>>>>;
  };
  sequence: {
    list: Read<Paged, Page<SequenceEntry<S, Value<S>>>>;
  };
  tree: {
    list: Read<{ parentNodeId: NodeId<S> | null } & Paged, Page<TreeEntry<S, Value<S>>>>;
  };
  text: {
    locate: Read<Locate, TextScalar<S> | null>;
    carried: Read<Locate, readonly string[]>;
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

const invalid = (what: string): never => {
  throw new EmbeddedInvalidArgumentError(`Invalid ${what}`);
};
const fields = (input: unknown, what: string): Record<string, unknown> =>
  record(input) ?? invalid(what);

export function pagination(value: unknown): { numItems: number; cursor: string | null } {
  const { numItems, cursor } = fields(value, "paginationOpts");
  if (
    typeof numItems !== "number" ||
    !Number.isSafeInteger(numItems) ||
    numItems < 1 ||
    (cursor !== null &&
      (typeof cursor !== "string" || new TextEncoder().encode(cursor).length > 256))
  )
    return invalid("paginationOpts");
  return { numItems, cursor };
}
