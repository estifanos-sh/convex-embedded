import { type Infer, v, type Value } from "convex/values";

import type { Base } from "../../sequence/diff";
import { Id } from "../../sequence/id";
import type { Edit, Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Field } from "../../sequence/v2/field";
import type { Leaf } from "../../sequence/v2/view";
import type { Reach } from "./reach";
import type { Window as WindowLaw } from "../../../../../docs/spec/fields/base.yaml";

/** {@link WindowLaw} */
export const windowValidator = v.object({
  path: v.array(v.string()),
  at: v.number(),
  cut: v.number(),
});
export type Window = Infer<typeof windowValidator>;

interface Held {
  readonly at: number;
  readonly ids: readonly Id[];
  readonly values: readonly Value[];
}

/** {@link WindowLaw} */
export class Windowed implements Base {
  private constructor(
    private readonly field: Field,
    private readonly held: ReadonlyMap<string, Held>,
    private readonly over: ReadonlySet<string>,
  ) {}

  static async read(this: void, reach: Reach, windows: readonly Window[]): Promise<Windowed> {
    const held = new Map<string, Held>();
    const over = new Set<string>();
    for (const { path, at, cut } of windows) {
      const leaves = await reach.span(Windowed.#path(path), at, at + cut);
      held.set(Windowed.#name(path), {
        at,
        ids: leaves.flatMap((leaf) => Windowed.#id(leaf)),
        values: leaves.map((leaf) => (leaf.data === undefined ? null : Values.decode(leaf.data))),
      });
      for (let end = 0; end <= path.length; end++) over.add(Windowed.#name(path.slice(0, end)));
    }
    await Windowed.#beyond(reach, reach.field.kind, []);
    return new Windowed(reach.field, held, over);
  }

  static async #beyond(this: void, reach: Reach, kind: Kind, path: Path): Promise<void> {
    switch (kind.kind) {
      case "map":
        await reach.read((field) => field.map(path));
        for (const [key, nested] of kind.fields)
          await Windowed.#beyond(reach, nested, [...path, { key }]);
        return;
      case "set":
        await reach.read((field) => field.set(path));
        return;
      case "text":
      case "rich":
        await reach.read((field) => field.text(path)?.render());
        return;
      default:
        return;
    }
  }

  on(field: Field): Windowed {
    return new Windowed(field, this.held, this.over);
  }

  get kind() {
    return this.field.kind;
  }

  text(path: Path) {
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
    const held = this.#held(path);
    if (held === undefined) this.field.each(path, parent, visit);
    else if (parent === undefined) held.ids.forEach((id) => visit(id));
  }

  values(path: Path, visit: (value: Value) => void): void {
    const held = this.#held(path);
    if (held === undefined) this.field.values(path, visit);
    else held.values.forEach((value) => visit(value));
  }

  same(path: Path, written: Value): boolean {
    const name = Windowed.#keys(path);
    return (name === undefined || !this.over.has(name)) && this.field.same(path, written);
  }

  sameItem(path: Path, item: Id, written: Value): boolean {
    return this.field.sameItem(path, item, written);
  }

  ranked(edits: readonly Edit[]): Edit[] {
    return edits.map((edit) => {
      const at = this.#held(edit.path)?.at ?? 0;
      const change = edit.change;
      if (at === 0) return edit;
      if (change.kind === "place" || change.kind === "retract")
        return { path: edit.path, change: { ...change, rank: change.rank + at } };
      if (change.kind === "move")
        return {
          path: edit.path,
          change: { ...change, at: change.at + at, rank: change.rank + at },
        };
      return edit;
    });
  }

  #held(path: Path): Held | undefined {
    const name = Windowed.#keys(path);
    return name === undefined ? undefined : this.held.get(name);
  }

  static #id(this: void, leaf: Leaf): Id[] {
    const id = Id.decode(leaf.key);
    return id === undefined ? [] : [id];
  }

  static #path(this: void, keys: readonly string[]): Path {
    return keys.map((key) => ({ key }));
  }

  static #keys(this: void, path: Path): string | undefined {
    const keys: string[] = [];
    for (const step of path) {
      if (!("key" in step)) return undefined;
      keys.push(step.key);
    }
    return Windowed.#name(keys);
  }

  static #name(this: void, keys: readonly string[]): string {
    return JSON.stringify(keys);
  }
}
