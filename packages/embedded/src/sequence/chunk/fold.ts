/** {@link Composed} */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { type Kind, fieldKind } from "../schema";
import { valueField } from "../values";
import type { Chunk } from "./codec";
import { ItemId } from "./items";
import type { Ids } from "./ids";
import { DICTIONARY, type Inc } from "./key";
import type { Op } from "./op";
import type { Slots } from "./slots";
import type { Values as MarkValues } from "./values";
import type { Born } from "../../../../../docs/spec/fields/merge.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Paged } from "../../../../../docs/spec/fields/log.yaml";

export type Content = "text" | "marks" | "list" | "tree" | "keyed";

/** {@link Composed} */
const CONTAINED = new Set<Kind["kind"]>(["text", "rich", "list", "tree"]);

/** {@link Composed} */
export type Address = readonly string[];

export interface Edited {
  readonly address: Address;
  readonly ops: readonly Op[];
}

export interface Chunks {
  read(inc: Inc): Chunk;
  stored?(number: Inc, payload: "chunk" | "ids" | "slots"): Uint8Array | undefined;
  ids?(number: Inc): Ids;
  slots?(number: Inc): Slots;
  values?(number: Inc): MarkValues;
}

/** {@link Paged} */
export interface Bound {
  readonly bytes: number;
  readonly chars: number;
  readonly runs: number;
}

export interface Next {
  inc: Inc;
}

export class Fold {
  /** {@link Paged} */
  static readonly RUNS = 256;

  constructor(readonly kind: Kind) {}

  /** {@link Composed} */
  get addresses(): Address[] {
    return [[], ...this.contained];
  }

  /** {@link Composed} */
  get contained(): Address[] {
    const out: Address[] = [];
    Fold.#nested(this.kind, [], out);
    return out;
  }

  /** {@link Composed} */
  static segment(this: void, id: ItemId): string {
    return `$${id.text}`;
  }

  /** {@link Composed} */
  static named(this: void, address: Address, names: readonly number[]): Address | undefined {
    let out: string[] | undefined;
    for (const [at, key] of address.entries()) {
      const id = key.startsWith("$") ? ItemId.decode(key.slice(1)) : undefined;
      if (id === undefined || typeof id.author.who === "number") continue;
      out ??= [...address];
      out[at] = Fold.segment(id.resolved(names));
    }
    return out;
  }

  static #nested(kind: Kind, path: string[], out: Address[]): void {
    if (kind.kind !== "map") return;
    for (const [key, inner] of kind.fields) {
      path.push(key);
      if (inner.kind === "map") Fold.#nested(inner, path, out);
      else if (CONTAINED.has(inner.kind)) out.push([...path]);
      path.pop();
    }
  }

  get content(): Content {
    switch (this.kind.kind) {
      case "text":
        return "text";
      case "rich":
        return "marks";
      case "list":
        return "list";
      case "tree":
        return "tree";
      case "map":
      case "set":
      case "count":
      case "cell":
        return "keyed";
      case "value":
        throw new EmbeddedInvariantError("sequence: a plain value is no container");
    }
  }

  at(address: Address): Kind {
    let at: Kind | undefined = this.kind;
    for (const key of address)
      at =
        at === undefined
          ? undefined
          : (at.kind === "list" || at.kind === "tree") && key.startsWith("$")
            ? at.item
            : fieldKind(at, key);
    if (at === undefined) throw new EmbeddedInvariantError("sequence: an address its kind lacks");
    return at;
  }

  /** {@link Born} */
  reserve(value: Value): number {
    return Fold.#reserve(this.kind, value);
  }

  static #reserve(kind: Kind, value: Value): number {
    let index = 0;
    if (kind.kind === "map")
      for (const [key, inner] of kind.fields) {
        const held = valueField(value, key);
        if (held !== undefined) index = Math.max(index, Fold.#reserve(inner, held));
      }
    else if ((kind.kind === "list" || kind.kind === "tree") && Array.isArray(value))
      for (const item of value) {
        const named = valueField(item, "_id");
        const who = typeof named === "string" ? ItemId.decode(named)?.author.who : undefined;
        if (typeof who === "number" && who + 1 < DICTIONARY) index = Math.max(index, who + 1);
        index = Math.max(index, Fold.#reserve(kind.item, item));
      }
    return index;
  }
}
