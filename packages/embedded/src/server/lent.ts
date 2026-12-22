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

  get(target: GenericDocument, key: string | symbol): unknown {
    if (key === PLAIN) {
      for (const field of Object.keys(target)) this.#take(target, field);
      return target;
    }
    return typeof key === "string" && Object.hasOwn(target, key)
      ? this.#take(target, key)
      : Reflect.get(target, key);
  }

  getOwnPropertyDescriptor(
    target: GenericDocument,
    key: string | symbol,
  ): PropertyDescriptor | undefined {
    if (typeof key === "string" && Object.hasOwn(target, key)) this.#take(target, key);
    return Reflect.getOwnPropertyDescriptor(target, key);
  }

  set(target: GenericDocument, key: string | symbol, value: unknown): boolean {
    if (typeof key === "string") this.#own.add(key);
    return Reflect.set(target, key, value);
  }

  defineProperty(
    target: GenericDocument,
    key: string | symbol,
    descriptor: PropertyDescriptor,
  ): boolean {
    if (typeof key === "string") this.#own.add(key);
    return Reflect.defineProperty(target, key, descriptor);
  }

  /** {@link Owned}, {@link Hosted} */
  #take(target: GenericDocument, field: string): unknown {
    if (this.#own.has(field)) return target[field];
    this.#own.add(field);
    const kind = this.viewing.get(field);
    const held: unknown =
      kind !== undefined && this.views !== undefined
        ? this.views.read(this.table, this.stored, field, kind)
        : target[field];
    if (typeof held !== "object" || held === null) {
      if (held !== target[field]) Value.put(target, field, held);
      return held;
    }
    const copy = Value.clone(held);
    Value.put(target, field, copy);
    return copy;
  }
}
