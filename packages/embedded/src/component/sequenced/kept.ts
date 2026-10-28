import type { Value } from "convex/values";

import type { Base } from "../../sequence/diff";
import type { Id } from "../../sequence/id";
import type { Path } from "../../sequence/op";
import { type Kind, Schema } from "../../sequence/schema";
import type { Text } from "../../sequence/v2/text";
import type { Leaf } from "../../sequence/v2/view";
import { Values } from "../../sequence/values";

/**
 * The write law's base over a field's `B` and the value `B` renders: whether a kept item renders
 * what is written is read off that value by the item's `_id`, so the compile restores no kept
 * item's container to render it a second time. Every other read is `B`'s field's.
 */
export class Kept implements Base {
  #items: Map<string, Value> | undefined;

  constructor(
    private readonly field: Base,
    private readonly value: Value,
  ) {}

  get kind(): Kind {
    return this.field.kind;
  }

  text(path: Path): Text | undefined {
    return this.field.text(path);
  }

  count(path: Path): number {
    return this.field.count(path);
  }

  cell(path: Path): Value | undefined {
    return this.field.cell(path);
  }

  set(path: Path): readonly Leaf[] {
    return this.field.set(path);
  }

  map(path: Path): ReadonlyMap<string, Value> {
    return this.field.map(path);
  }

  each(path: Path, parent: Id | undefined, visit: (item: Id) => void): void {
    this.field.each(path, parent, visit);
  }

  values(path: Path, visit: (value: Value) => void): void {
    this.field.values(path, visit);
  }

  same(path: Path, written: Value): boolean {
    return this.field.same(path, written);
  }

  /**
   * As the field answers it: an item whose kind holds a list never compares, and otherwise its
   * render, but its `_id` and a tree node's `children`, holds exactly what `written` holds but
   * those two.
   */
  sameItem(path: Path, item: Id, written: Value): boolean {
    const list = Schema.at(this.field.kind, path);
    const kind = list === undefined ? undefined : Schema.item(list);
    if (kind === undefined || Kept.#lists(kind)) return false;
    this.#items ??= Kept.#index(this.field.kind, this.value);
    const shown = Values.object(this.#items.get(item.text));
    const fields = Values.object(written);
    if (shown === undefined || fields === undefined) return false;
    const tree = list?.kind === "tree";
    let held = 0;
    for (const [key, value] of Object.entries(fields)) {
      if (key === "_id" || key === "children") continue;
      held += 1;
      const mine = shown[key];
      if (mine === undefined || !Values.equal(mine, value)) return false;
    }
    let keys = 0;
    for (const key of Object.keys(shown))
      if (key !== "_id" && !(tree && key === "children")) keys++;
    return held === keys;
  }

  /** Whether a container of `kind` holds a list, whose render the field never keeps. */
  static #lists(this: void, kind: Kind): boolean {
    if (kind.kind === "list" || kind.kind === "tree") return true;
    return kind.kind === "map" && kind.fields.some(([, nested]) => Kept.#lists(nested));
  }

  /** Every list item and tree node `value` renders, by its `_id`. */
  static #index(this: void, kind: Kind, value: Value): Map<string, Value> {
    const out = new Map<string, Value>();
    const walk = (at: Kind, held: Value | undefined): void => {
      if (at.kind === "map") {
        const fields = Values.object(held);
        if (fields !== undefined) for (const [key, nested] of at.fields) walk(nested, fields[key]);
        return;
      }
      if ((at.kind !== "list" && at.kind !== "tree") || Schema.plain(at) || !Array.isArray(held))
        return;
      for (const item of held) {
        const id = Values.object(item)?.["_id"];
        if (typeof id === "string") out.set(id, item);
        walk(at.item, item);
        if (at.kind === "tree") walk(at, Values.object(item)?.["children"]);
      }
    };
    walk(kind, value);
    return out;
  }
}
