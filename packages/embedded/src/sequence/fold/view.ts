import type { Value } from "convex/values";

import type { Base, Prose, Rendered } from "../diff";
import type { Id } from "../id";
import { type Path, child } from "../op";
import type { Kind } from "../schema";
import { Schema } from "../schema";
import { Members as Leaves } from "../v2/keyed";
import type { Leaf } from "../v2/view";
import type { List } from "./list";
import type { Overlay } from "./stance";
import type { Rows, Seen } from "./rows";
import type { Held } from "./field";
import type { Work } from "./work";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";
import type { Unwritten } from "../../../../../docs/spec/fields/kinds.yaml";

class Shown implements Prose {
  readonly rich: { render(): readonly Rendered[] };
  /** A fold's mark names its first and last scalars, never covers. */
  readonly order = { pieces: (): (readonly [Id, number])[] => [] };

  constructor(
    readonly text: string,
    marks: readonly Rendered[],
  ) {
    this.rich = { render: () => marks };
  }

  render(): string {
    return this.text;
  }
}

/** {@link Filter} */
export class View implements Base {
  readonly #rows: Rows;
  readonly #seen: Seen;
  readonly #work: Work;
  readonly #held: ReadonlyMap<string, Held>;
  readonly #slot: (path: Path) => string;
  readonly #texts = new Map<string, Shown>();
  readonly #overlays = new Map<string, Overlay>();

  constructor(
    readonly kind: Kind,
    rows: Rows,
    held: ReadonlyMap<string, Held>,
    slot: (path: Path) => string,
    seen: Seen,
    work: Work,
  ) {
    this.#rows = rows;
    this.#seen = seen;
    this.#work = work;
    this.#held = held;
    this.#slot = slot;
  }

  #container(path: Path): Held["container"] | undefined {
    return this.#held.get(this.#slot(path))?.container;
  }

  text(path: Path): Prose | undefined {
    const key = this.#slot(path);
    const known = this.#texts.get(key);
    if (known !== undefined) return known;
    const held = this.#held.get(key)?.container;
    if (held?.kind !== "text") return undefined;
    const rich = Schema.at(this.kind, path)?.kind === "rich";
    const [text, marks] = held.text.rendered(this.#rows, this.#seen, rich, this.#work);
    const shown = new Shown(text, marks);
    this.#texts.set(key, shown);
    return shown;
  }

  #overlay(key: string, list: List): Overlay {
    let overlay = this.#overlays.get(key);
    if (overlay === undefined) {
      overlay = list.overlay(this.#rows, this.#seen, this.#work);
      this.#overlays.set(key, overlay);
    }
    return overlay;
  }

  count(path: Path): number {
    const held = this.#container(path);
    return held?.kind === "count" ? held.count.value(this.#rows, this.#seen, this.#work) : 0;
  }

  cell(path: Path): Value | undefined {
    const held = this.#container(path);
    return held?.kind === "cell" ? held.cell.value(this.#rows, this.#seen, this.#work) : undefined;
  }

  set(path: Path): readonly Leaf[] {
    const held = this.#container(path);
    return held?.kind === "set"
      ? held.set.members(this.#rows, this.#seen, this.#work).map((member) => Leaves.added(member))
      : [];
  }

  map(path: Path): ReadonlyMap<string, Value> {
    const held = this.#container(path);
    const plain: { [key: string]: Value } = {};
    if (held?.kind === "map") held.map.plain(this.#rows, this.#seen, this.#work, plain);
    return new Map(Object.entries(plain));
  }

  each(path: Path, parent: Id | undefined, visit: (item: Id) => void): void {
    const held = this.#container(path);
    if (held?.kind !== "list") return;
    const overlay = this.#overlay(this.#slot(path), held.list);
    held.list.rendered(this.#rows, this.#seen, overlay, parent, new Map(), this.#work, (item) => {
      visit(item);
      return true;
    });
  }

  values(path: Path, visit: (value: Value) => void): void {
    const held = this.#container(path);
    if (held?.kind !== "list") return;
    this.each(path, undefined, (id) => visit(held.list.items.get(id.key)?.[1].value ?? null));
  }

  same(): boolean {
    return false;
  }

  /** {@link Unwritten} */
  static reached(held: Held["container"] | undefined, rows: Rows, seen: Seen, work: Work): boolean {
    if (held === undefined) return false;
    if (seen.whole) return true;
    switch (held.kind) {
      case "text":
        return held.text.pos.reached(rows, seen, work);
      case "list":
        return held.list.reached(rows, seen, work);
      case "map":
        return held.map.reached(rows, seen, work);
      case "set":
        return held.set.reached(rows, seen, work);
      case "count":
        return held.count.reached(rows, seen, work);
      case "cell":
        return held.cell.best(rows, seen, work) !== undefined;
    }
  }

  /** {@link Unwritten} */
  static renders(
    held: ReadonlyMap<string, Held>,
    slot: (path: Path) => string,
    [rows, seen]: readonly [Rows, Seen],
    path: Path,
    kind: Kind | undefined,
    work: Work,
  ): boolean {
    if (View.reached(held.get(slot(path))?.container, rows, seen, work)) return true;
    if (kind?.kind !== "map") return false;
    for (const [key, nested] of kind.fields)
      if (View.renders(held, slot, [rows, seen], child(path, { key }), nested, work)) return true;
    return false;
  }

  unreached(path: Path): boolean {
    const last = path.at(-1);
    if (last !== undefined && !("key" in last)) return false;
    const held = last === undefined ? this.#container(Schema.presence) : undefined;
    const parent = last === undefined ? undefined : this.#container(path.slice(0, -1));
    const register =
      held?.kind === "cell"
        ? held.cell
        : last !== undefined && parent?.kind === "map"
          ? parent.map.keys.get(last.key)
          : undefined;
    const assigned = register?.value(this.#rows, this.#seen, this.#work) !== undefined;
    return !assigned && !this.#renders(path, Schema.at(this.kind, path));
  }

  unset(path: Path): boolean | undefined {
    const last = path.at(-1);
    if (last === undefined || !("key" in last)) return undefined;
    const parent = this.#container(path.slice(0, -1));
    const best =
      parent?.kind === "map"
        ? parent.map.keys.get(last.key)?.best(this.#rows, this.#seen, this.#work)
        : undefined;
    if (best !== undefined) return best.value === undefined;
    return this.#renders(path, Schema.at(this.kind, path)) ? false : undefined;
  }

  removed(): boolean {
    const held = this.#container(Schema.presence);
    if (held?.kind !== "cell") return false;
    const best = held.cell.best(this.#rows, this.#seen, this.#work);
    return best !== undefined && best.value === undefined;
  }

  #renders(path: Path, kind: Kind | undefined): boolean {
    return View.renders(this.#held, this.#slot, [this.#rows, this.#seen], path, kind, this.#work);
  }

  sameItem(): boolean {
    return false;
  }
}
