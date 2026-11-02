import type { Value } from "convex/values";

import { Key } from "../../sequence/key";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Window as WindowLaw } from "../../../../../docs/spec/fields/base.yaml";
import type { Based } from "./answers";
import type { Window } from "./windowed";

/** {@link WindowLaw} */
export class Windows {
  readonly #windows: Window[] = [];

  private constructor() {}

  /** `written` cut to its windows on `base`, when `base` is a sealed read of a field of `kind`. */
  static cut(
    this: void,
    kind: Kind | undefined,
    base: Pick<Based, "token" | "state" | "value">,
    written: Value,
  ): { readonly written: Value; readonly windows?: Window[] } {
    if (kind === undefined || base.token === "" || base.state === undefined) return { written };
    if (base.value === undefined) return { written };
    const cut = Windows.of(kind, base.value, written);
    return { written: cut.written, windows: [...cut.windows] };
  }

  static of(
    this: void,
    kind: Kind,
    base: Value,
    written: Value,
  ): { readonly written: Value; readonly windows: readonly Window[] } {
    const windows = new Windows();
    return { written: windows.#value(kind, [], base, written), windows: windows.#windows };
  }

  #value(kind: Kind, path: readonly string[], base: Value | undefined, written: Value): Value {
    if (kind.kind === "list" && Array.isArray(written))
      return this.#list(kind, path, Array.isArray(base) ? base : [], written);
    const fields = kind.kind === "map" ? Values.object(written) : undefined;
    if (kind.kind !== "map" || fields === undefined) return written;
    const held = Values.object(base);
    const cuts = new Map<string, Value>();
    for (const [key, nested] of kind.fields) {
      const value = Object.hasOwn(fields, key) ? fields[key] : undefined;
      if (value === undefined) continue;
      const cut = this.#value(nested, [...path, key], held?.[key], value);
      if (cut !== value) cuts.set(key, cut);
    }
    if (cuts.size === 0) return written;
    const out: { [key: string]: Value } = {};
    for (const [key, value] of Object.entries(fields))
      if (value !== undefined) out[key] = cuts.get(key) ?? value;
    return out;
  }

  #list(
    kind: Kind & { readonly kind: "list" },
    path: readonly string[],
    held: readonly Value[],
    written: readonly Value[],
  ): Value[] {
    const plain = Schema.plain(kind);
    const same = (a: Value, b: Value): boolean =>
      plain ? (typeof a === "string" ? a === b : Key.same(a, b)) : Values.equal(a, b);
    let prefix = 0;
    while (
      prefix < held.length &&
      prefix < written.length &&
      same(held[prefix] ?? null, written[prefix] ?? null)
    )
      prefix++;
    let suffix = 0;
    while (
      suffix < held.length - prefix &&
      suffix < written.length - prefix &&
      same(held[held.length - 1 - suffix] ?? null, written[written.length - 1 - suffix] ?? null)
    )
      suffix++;
    const kept = plain
      ? Windows.#widened(held, written, prefix, suffix)
      : Windows.#owned(held, written, prefix, suffix);
    if (kept === undefined) prefix = suffix = 0;
    else suffix = kept;
    this.#windows.push({ path: [...path], at: prefix, cut: held.length - prefix - suffix });
    return written.slice(prefix, written.length - suffix);
  }

  static #widened(
    this: void,
    held: readonly Value[],
    written: readonly Value[],
    prefix: number,
    suffix: number,
  ): number {
    if (suffix === 0) return 0;
    const counts = new Map<string, number>();
    for (let at = prefix; at < held.length - suffix; at++) {
      const key = Key.text(held[at] ?? null);
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    for (let at = prefix; at < written.length - suffix; at++) {
      const key = Key.text(written[at] ?? null);
      counts.set(key, (counts.get(key) ?? 0) - 1);
    }
    for (const [key, count] of counts) if (count === 0) counts.delete(key);
    if (counts.size === 0) return suffix;
    let out = suffix;
    for (let at = held.length - suffix; at < held.length; at++)
      if (counts.has(Key.text(held[at] ?? null))) out = held.length - at - 1;
    return out;
  }

  static #owned(
    this: void,
    held: readonly Value[],
    written: readonly Value[],
    prefix: number,
    suffix: number,
  ): number | undefined {
    const ids = new Set<Value | undefined>();
    for (let at = prefix; at < held.length - suffix; at++)
      ids.add(Values.get(held[at] ?? null, "_id"));
    for (let at = prefix; at < written.length - suffix; at++) {
      const id = Values.get(written[at] ?? null, "_id");
      if (id === undefined) continue;
      if (typeof id !== "string" || !ids.delete(id)) return undefined;
    }
    return suffix;
  }
}
