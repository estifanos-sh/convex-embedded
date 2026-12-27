/** {@link Composed} */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { type Kind, emptyValue, fieldKind } from "../schema";
import { equalValues, valueField, valueObject } from "../values";
import { Chunk } from "./codec";
import { type Item, ItemId } from "./items";
import type { Ids } from "./ids";
import { DICTIONARY, type Inc } from "./key";
import { Keyeds } from "./keyed";
import { KeyMaps } from "./keymaps";
import { type Identity, renderList } from "./list";
import { Marks } from "./marks";
import type { Op } from "./op";
import { Router } from "./router";
import type { Slots } from "./slots";
import { Text } from "./text";
import { renderTree } from "./tree";
import type { Values as MarkValues } from "./values";
import type { Born } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Composed,
  Omitted,
  Opaque,
  Unwritten,
  Values as Plain,
} from "../../../../../docs/spec/fields/kinds.yaml";
import type { Paged } from "../../../../../docs/spec/fields/log.yaml";

export type Content = "text" | "marks" | "list" | "tree" | "keyed";

/** {@link Composed} */
const CONTAINED = new Set<Kind["kind"]>(["text", "rich", "list", "tree"]);

/** {@link Composed} */
const FIRST = 1;

/** {@link Composed} */
export type Address = readonly string[];

export interface View {
  readonly router: Router;
  readonly maps: KeyMaps;
  readonly chunks: readonly Chunk[];
  readonly ids: readonly Ids[];
  readonly slots: readonly Slots[];
  readonly values: readonly MarkValues[];
}

export interface Views {
  view(address: Address): View;
}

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

  /** {@link Composed} */
  static empty(this: void, kind: Kind, floor = 0): View {
    const listed = kind.kind === "list" || kind.kind === "tree";
    return {
      router: new Router([{ inc: floor + FIRST, version: 0, chars: 0 }]),
      maps: new KeyMaps(),
      chunks: [
        listed ? Chunk.list(floor + FIRST, new Text(), []) : new Chunk(floor + FIRST, new Text()),
      ],
      ids: [],
      slots: [],
      values: [],
    };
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

  /** {@link Unwritten} {@link Omitted} */
  render(views: Views): Value {
    return this.placed((address, inner) =>
      new Fold(inner).value(views.view(address), [address, views]),
    );
  }

  placed(value: (address: Address, kind: Kind) => Value): Value {
    let root = value([], this.kind);
    for (const address of this.contained) {
      const inner = this.at(address);
      const held = value(address, inner);
      const shown = !equalValues(held, emptyValue(inner));
      root = Fold.#lodged(root, address, 0, held, shown) ?? root;
    }
    return root;
  }

  listed(chunks: readonly Chunk[]): Value[] {
    const { kind } = this;
    if (kind.kind !== "list")
      throw new EmbeddedInvariantError("sequence: a list's items of no list");
    const identity = Fold.#identity(kind.item);
    return renderList(chunks).map((item) =>
      identity === "value" ? item.value : Fold.#shown(item, undefined, kind.item),
    );
  }

  node(item: Item, parent: ItemId | undefined): Value {
    return Fold.#shown(item, parent, this.kind);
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

  static #lodged(
    at: Value | undefined,
    path: Address,
    depth: number,
    value: Value,
    shown: boolean,
  ): Value | undefined {
    const key = path[depth] ?? "";
    const fields = valueObject(at);
    if (at !== undefined && fields === undefined)
      throw new EmbeddedInvariantError("sequence: a nested container under a value not a map");
    const held = fields?.[key];
    if (depth + 1 === path.length)
      return held !== undefined || shown ? { ...fields, [key]: value } : at;
    const child = Fold.#lodged(held, path, depth + 1, value, shown);
    return child === undefined || child === held ? at : { ...fields, [key]: child };
  }

  static reached(this: void, written: Value, path: Address): Value | undefined {
    let at: Value | undefined = written;
    for (const key of path) at = valueField(at, key);
    return at;
  }

  /** {@link Opaque} */
  value(view: View, at?: readonly [Address, Views]): Value {
    const { kind } = this;
    switch (kind.kind) {
      case "text": {
        let out = "";
        for (const chunk of view.chunks) out += chunk.text.render();
        return out;
      }
      case "rich": {
        let text = "";
        for (const chunk of view.chunks) text += chunk.text.render();
        const marks = Marks.shown(view.chunks, view.values).map(({ from, key, to, value }) => ({
          from,
          key,
          to,
          value,
        }));
        return { marks, text };
      }
      case "list": {
        if (at === undefined) return this.listed(view.chunks);
        const identity = Fold.#identity(kind.item);
        const inner = new Inner(kind.item, at[0]);
        return renderList(view.chunks).map((item) =>
          identity === "value" ? item.value : inner.shown(item, undefined, at[1]),
        );
      }
      case "tree": {
        Fold.#identity(kind.item);
        const inner = at === undefined ? undefined : new Inner(kind.item, at[0]);
        return renderTree(view.chunks, view.ids).map((node) =>
          inner === undefined || at === undefined
            ? Fold.#shown(node.item, node.parent, kind.item)
            : inner.shown(node.item, node.parent, at[1]),
        );
      }
      case "map":
      case "set":
      case "count":
      case "cell":
        return new Keyeds(kind).render(view.slots);
      case "value":
        throw new EmbeddedInvariantError("sequence: a plain value is no container");
    }
  }

  /** {@link Plain} */
  static #identity(item: Kind): Identity {
    if (item.kind === "value") return "value";
    if (item.kind === "map") return "id";
    throw new EmbeddedInvariantError(
      "sequence: a list item or tree node that is neither a plain value nor an object",
    );
  }

  static lodged(this: void, at: Value, path: Address, value: Value, shown: boolean): Value {
    return Fold.#lodged(at, path, 0, value, shown) ?? at;
  }

  static #shown(item: Item, parent: ItemId | undefined, declared: Kind): Value {
    const fields = valueObject(item.value);
    if (fields === undefined)
      throw new EmbeddedInvariantError("sequence: an object list's item that is not an object");
    const out: Record<string, Value> = {};
    for (const [key, value] of Object.entries(fields)) if (value !== undefined) out[key] = value;
    const nested =
      item.keyed === undefined ? undefined : valueObject(new Keyeds(declared).render([item.keyed]));
    for (const [key, value] of Object.entries(nested ?? {}))
      if (value !== undefined) out[key] = value;
    out._id = item.id.text;
    if (parent !== undefined) out.parent = parent.text;
    return out;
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

/** {@link Composed} */
class Inner {
  readonly #contained: Address[];

  constructor(
    readonly declared: Kind,
    readonly address: Address,
  ) {
    this.#contained = new Fold(declared).contained;
  }

  at(id: ItemId, path: Address): Address {
    return [...this.address, Fold.segment(id), ...path];
  }

  /** {@link Composed} */
  shown(item: Item, parent: ItemId | undefined, views: Views): Value {
    const declared = new Fold(this.declared);
    let out = declared.node(item, parent);
    for (const path of this.#contained) {
      const inner = declared.at(path);
      const address = this.at(item.id, path);
      const value = new Fold(inner).value(views.view(address), [address, views]);
      out = Fold.lodged(out, path, value, true);
    }
    return out;
  }
}
