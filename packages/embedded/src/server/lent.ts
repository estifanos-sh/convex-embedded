import type { GenericDocument } from "convex/server";

import { Value } from "../client/value";
import { EMBEDDED, Embedded } from "../schema/embedded";
import type { Kind } from "../sequence/schema";
import { PLAIN } from "./clones";
import { Views } from "./views";
import type { Owned } from "../../../../docs/spec/mutations/replay.yaml";
import type { Hosted } from "../../../../docs/spec/fields/log.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";
import type { Returned } from "../../../../docs/spec/fields/disclosure.yaml";

/** {@link Unreturned} */
export interface Noted {
  readonly tops: ReadonlySet<string>;
  note(field: string): void;
}

/** {@link Unreturned} */
interface Loans {
  readonly noted: Noted;
  readonly lending: Map<string, { readonly held: unknown; readonly get: () => unknown }>;
  readonly unread: Set<string>;
  readonly handed: Set<string>;
}

/** {@link Owned}, {@link Hosted} */
export class Lent implements ProxyHandler<GenericDocument> {
  readonly #own = new Set<string>();
  /** {@link Returned} */
  #reached = false;
  /** {@link Unreturned} */
  readonly #noting: Loans | undefined;
  #embedded: Embedded | undefined;
  readonly #target: GenericDocument;

  /** {@link Owned} */
  readonly row: GenericDocument;

  constructor(
    private readonly views: Views | undefined,
    private readonly table: string,
    private readonly stored: GenericDocument,
    private readonly viewing: ReadonlyMap<string, Kind>,
    lent: GenericDocument,
    noted?: Noted,
  ) {
    const { [EMBEDDED]: _held, ...rest }: GenericDocument = lent;
    let absent: GenericDocument | undefined;
    if (views !== undefined)
      for (const name of viewing.keys())
        if (!Object.hasOwn(rest, name) && this.#viewed(name))
          Value.put((absent ??= {}), name, undefined);
    const copy: GenericDocument = absent === undefined ? rest : { ...rest, ...absent };
    if (noted !== undefined) {
      const noting = {
        noted,
        lending: new Map(),
        unread: new Set<string>(),
        handed: new Set<string>(),
      };
      this.#noting = noting;
      for (const top of noted.tops) if (Object.hasOwn(copy, top)) this.#lend(copy, top, noting);
    }
    this.#target = copy;
    this.row = new Proxy(copy, this);
  }

  get(target: GenericDocument, key: string | symbol, receiver: unknown): unknown {
    if (key === PLAIN) {
      for (const field of Object.keys(target)) {
        this.#take(target, field);
        this.#read(field);
      }
      return target;
    }
    if (typeof key === "string") {
      this.#take(target, key);
      this.#read(key);
    }
    return Reflect.get(target, key, receiver);
  }

  getOwnPropertyDescriptor(
    target: GenericDocument,
    key: string | symbol,
  ): PropertyDescriptor | undefined {
    if (typeof key === "string") {
      this.#take(target, key);
      const lending = this.#noting?.lending.get(key);
      if (lending !== undefined && !Reflect.isExtensible(target) && this.#lent(key))
        this.#materialize(key, lending.held);
      this.#read(key);
    }
    return Reflect.getOwnPropertyDescriptor(target, key);
  }

  set(target: GenericDocument, key: string | symbol, value: unknown, receiver: unknown): boolean {
    if (typeof key === "string" && receiver === this.row) {
      this.#take(target, key);
      const own = Reflect.getOwnPropertyDescriptor(target, key);
      if (own !== undefined && "value" in own)
        return own.writable === true && this.defineProperty(target, key, { value });
    }
    return Reflect.set(target, key, value, receiver);
  }

  deleteProperty(target: GenericDocument, key: string | symbol): boolean {
    const deleted = Reflect.deleteProperty(target, key);
    if (deleted) this.#reached = true;
    if (deleted && typeof key === "string") {
      this.#noting?.handed.delete(key);
      this.#noting?.unread.delete(key);
    }
    return deleted;
  }

  defineProperty(
    target: GenericDocument,
    key: string | symbol,
    descriptor: PropertyDescriptor,
  ): boolean {
    if (typeof key !== "string") return Reflect.defineProperty(target, key, descriptor);
    this.#take(target, key);
    const lending = this.#noting?.lending.get(key);
    const settles =
      "value" in descriptor || "writable" in descriptor || descriptor.configurable === false;
    const lent = lending !== undefined && this.#lent(key);
    if (lent && settles) this.#materialize(key, lending.held);
    const accessor = "get" in descriptor || "set" in descriptor;
    const defined = Reflect.defineProperty(
      target,
      key,
      lent && accessor ? { get: undefined, set: undefined, ...descriptor } : descriptor,
    );
    if (!defined) return false;
    this.#own.add(key);
    this.#reached = true;
    const written = "value" in descriptor || "get" in descriptor || "set" in descriptor;
    const kept =
      !written ||
      (lending !== undefined && Reflect.getOwnPropertyDescriptor(target, key)?.get === lending.get);
    if (!kept) {
      this.#noting?.handed.delete(key);
      this.#noting?.unread.delete(key);
    }
    return true;
  }

  /** {@link Unreturned} */
  handed(field: string): boolean {
    return this.#noting?.handed.has(field) === true;
  }

  /** {@link Returned} */
  get shown(): ((field: string) => unknown) | undefined {
    if (this.#reached) return undefined;
    return (field) =>
      this.#lent(field)
        ? this.#noting?.lending.get(field)?.held
        : this.#own.has(field)
          ? this.#target[field]
          : this.#held(field);
  }

  /** {@link Unreturned} */
  #lent(top: string): boolean {
    const get = this.#noting?.lending.get(top)?.get;
    return get !== undefined && Reflect.getOwnPropertyDescriptor(this.#target, top)?.get === get;
  }

  /** {@link Unreturned} */
  #read(key: string): void {
    const noting = this.#noting;
    if (noting === undefined || !noting.unread.has(key) || this.#lent(key)) return;
    noting.unread.delete(key);
    noting.noted.note(key);
  }

  /** {@link Unreturned} */
  #materialize(top: string, held: unknown): unknown {
    if (!this.#lent(top)) return this.#target[top];
    const value = Value.clone(held);
    if (typeof value === "object" && value !== null) this.#reached = true;
    Reflect.defineProperty(this.#target, top, {
      value,
      writable: true,
      enumerable: Reflect.getOwnPropertyDescriptor(this.#target, top)?.enumerable === true,
      configurable: true,
    });
    return value;
  }

  /** {@link Unreturned} */
  #lend(copy: GenericDocument, top: string, noting: Loans): void {
    const held: unknown = copy[top];
    const { noted, lending, unread, handed } = noting;
    const enumerable = (receiver: object): boolean =>
      Reflect.getOwnPropertyDescriptor(receiver === this.row ? this.#target : receiver, top)
        ?.enumerable ?? true;
    const accessors = {
      get: (): unknown => {
        if (unread.delete(top)) noted.note(top);
        return this.#materialize(top, held);
      },
      set(this: object, value: unknown) {
        Object.defineProperty(this, top, {
          value,
          writable: true,
          enumerable: enumerable(this),
          configurable: true,
        });
      },
    };
    lending.set(top, { held, get: accessors.get });
    unread.add(top);
    handed.add(top);
    Object.defineProperty(copy, top, { ...accessors, enumerable: true, configurable: true });
    this.#own.add(top);
  }

  /** {@link Hosted} */
  #viewed(field: string): boolean {
    return Views.viewed(this.stored, (this.#embedded ??= Embedded.decode(this.stored)), field);
  }

  /** {@link Hosted} */
  #held(field: string): unknown {
    const kind = this.viewing.get(field);
    return kind !== undefined && this.views !== undefined && this.#viewed(field)
      ? this.views.read(this.table, this.stored, field, kind)
      : this.#target[field];
  }

  /** {@link Owned}, {@link Hosted} */
  #take(target: GenericDocument, field: string): void {
    if (this.#own.has(field) || !Object.hasOwn(target, field)) return;
    const held = this.#held(field);
    const reached = typeof held === "object" && held !== null;
    if (reached) this.#reached = true;
    Value.put(target, field, reached ? Value.clone(held) : held);
    this.#own.add(field);
  }
}
