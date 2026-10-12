import type { ContainerRef, ScalarId } from "./binding";
import type { ContainerKind } from "./operation";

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
type Locate = { index: bigint };
type TextScalar<S> = { id: ScalarId<S>; value: string };

/**
 * The reads an edit makes of its device's field: a locate, and the mark keys a window carries
 * over an insertion.
 */
interface Kinds<S> {
  cell: Empty;
  count: Empty;
  set: Empty;
  map: Empty;
  sequence: Empty;
  tree: Empty;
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
