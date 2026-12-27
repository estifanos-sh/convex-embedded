import { Builtins } from "../intl/builtins";
import type { Temporals } from "../temporal";
import { Core } from "./core";
import type { TemporalKind } from "./fields";
import { type Body, type Getter, shapes, shared } from "./kinds";
import { Instance, Made } from "./made";
import type { Get } from "./natives";
import type { Laid } from "../../../../../../docs/spec/runtime/shim.yaml";

/** {@link Laid} */
export type KindName = TemporalKind | "Duration";

/** {@link Laid} */
export class Kind {
  readonly #implementation: typeof Instance = class extends Instance {};

  constructor(
    readonly temporals: Temporals,
    readonly name: KindName,
  ) {
    Object.setPrototypeOf(this.#implementation.prototype, Object.prototype);
  }

  construct(args: unknown[]): object {
    return shapes[this.name].construct(this.temporals.core, args);
  }

  wrap(value: object): object {
    return new this.#implementation(new Made(this, value));
  }

  /** {@link Laid} */
  from(item: unknown, options: unknown): object {
    const method = `Temporal.${this.name}.from`;
    return this.wrap(this.temporals.core.held(this.name, item, options, method));
  }

  /** {@link Laid} */
  compare(one: unknown, two: unknown): unknown {
    const core = this.temporals.core;
    const method = `Temporal.${this.name}.compare`;
    const left = core.held(this.name, one, undefined, method);
    const right = core.held(this.name, two, undefined, method);
    return core.natives.temporalCall("compare", left, right);
  }

  /** {@link Laid} */
  install(temporal: object): void {
    const { length, refused = this.name, statics, getters, methods } = shapes[this.name];
    const constructor = Builtins.define(
      this.#implementation,
      this,
      this.name,
      length,
      `Method invoked on an object that is not Temporal.${refused}.`,
    );
    for (const [name, arity, body] of statics(this)) {
      Builtins.method(constructor, name, Builtins.named(body, name, arity));
    }
    const prototype: object = this.#implementation.prototype;
    for (const getter of getters) this.#getter(prototype, getter);
    for (const method of methods) {
      const [name, arity, body]: [string, number, Body?] =
        typeof method === "string" ? [method, ...shared[method]] : method;
      Builtins.method(prototype, name, Builtins.named(this.#method(name, body), name, arity));
    }
    Builtins.tag(prototype, `Temporal.${this.name}`);
    Builtins.method(temporal, this.name, constructor);
  }

  #receive(value: unknown, method: string): Made {
    const made = Instance.decode(value);
    if (made?.name !== this.name)
      throw Builtins.incompatible(`Temporal.${this.name}.prototype.${method}`, value);
    return made;
  }

  /** {@link Laid} */
  #getter(prototype: object, getter: Getter): void {
    const [name, check]: [Get, string] = typeof getter === "string" ? [getter, getter] : getter;
    const receive = (value: unknown): Made => this.#receive(value, check);
    const get = function (this: unknown): unknown {
      const made = receive(this);
      const value = made.core.natives.temporalGet(made.value, name);
      return name === "epochNanoseconds" ? BigInt(Core.text(value)) : value;
    };
    Object.defineProperty(prototype, name, {
      get: Builtins.named(get, `get ${name}`, 0),
      enumerable: false,
      configurable: true,
    });
  }

  /** {@link Laid} */
  #method(name: string, body: Body | undefined): (first: unknown, second: unknown) => unknown {
    const receive = (value: unknown): Made => this.#receive(value, name);
    const brand = `Temporal.${this.name}`;
    return {
      method(this: unknown, first: unknown, second: unknown): unknown {
        if (body !== undefined) return body(receive(this), first, second, this);
        throw new TypeError(
          `Do not use ${brand}.prototype.valueOf; use ${brand}.prototype.compare for comparison.`,
        );
      },
    }.method;
  }
}
