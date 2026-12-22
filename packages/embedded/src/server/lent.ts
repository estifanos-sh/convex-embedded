import type { GenericDocument } from "convex/server";

import { Value } from "../client/value";
import { EMBEDDED } from "../schema/embedded";
import type { Kind } from "../sequence/schema";
import { PLAIN } from "./clones";
import type { Views } from "./views";
import type { Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hosted } from "../../../../docs/spec/fields/log.yaml";

/** {@link Owned}, {@link Hosted} */
export class Lent implements ProxyHandler<GenericDocument> {
  readonly #own = new Set<string>();

  /** {@link Owned} */
  readonly row: GenericDocument;

  constructor(
    private readonly views: Views | undefined,
    private readonly table: string,
    private readonly stored: GenericDocument,
    private readonly viewing: ReadonlyMap<string, Kind>,
    lent: GenericDocument,
  ) {
    const copy: GenericDocument = {};
    for (const field of Object.keys(lent))
      if (field !== EMBEDDED) Value.put(copy, field, lent[field]);
    if (views !== undefined)
      for (const name of viewing.keys())
        if (!Object.hasOwn(copy, name)) Value.put(copy, name, undefined);
    this.row = new Proxy(copy, this);
  }

  get(target: GenericDocument, key: string | symbol, receiver: unknown): unknown {
    if (key === PLAIN) {
      for (const field of Object.keys(target)) this.#take(target, field);
      return target;
    }
    if (typeof key === "string") this.#take(target, key);
    return Reflect.get(target, key, receiver);
  }

  getOwnPropertyDescriptor(
    target: GenericDocument,
    key: string | symbol,
  ): PropertyDescriptor | undefined {
    if (typeof key === "string") this.#take(target, key);
    return Reflect.getOwnPropertyDescriptor(target, key);
  }

  set(target: GenericDocument, key: string | symbol, value: unknown, receiver: unknown): boolean {
    if (typeof key === "string" && Reflect.getOwnPropertyDescriptor(target, key)?.set !== undefined)
      return Reflect.set(target, key, value, receiver);
    const set = Reflect.set(target, key, value);
    if (set && typeof key === "string") this.#own.add(key);
    return set;
  }

  defineProperty(
    target: GenericDocument,
    key: string | symbol,
    descriptor: PropertyDescriptor,
  ): boolean {
    if (typeof key === "string") this.#take(target, key);
    const defined = Reflect.defineProperty(target, key, descriptor);
    if (defined && typeof key === "string") this.#own.add(key);
    return defined;
  }

  /** {@link Owned}, {@link Hosted} */
  #take(target: GenericDocument, field: string): void {
    if (this.#own.has(field) || !Object.hasOwn(target, field)) return;
    const kind = this.viewing.get(field);
    const held: unknown =
      kind !== undefined && this.views !== undefined
        ? this.views.read(this.table, this.stored, field, kind)
        : target[field];
    Value.put(target, field, typeof held === "object" && held !== null ? Value.clone(held) : held);
    this.#own.add(field);
  }
}
