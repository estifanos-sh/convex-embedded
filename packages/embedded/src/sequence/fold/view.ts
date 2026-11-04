import type { Value } from "convex/values";

import type { Base, Prose, Rendered } from "../diff";
import type { Id } from "../id";
import type { Path } from "../op";
import type { Kind } from "../schema";
import { Schema } from "../schema";
import { Members as Leaves } from "../v2/keyed";
import type { Leaf } from "../v2/view";
import type { Overlay } from "./list";
import type { Rows, Seen } from "./rows";
import type { Held } from "./field";
import type { Work } from "./work";
import type { Filter } from "../../../../../docs/spec/fields/merge.yaml";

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
    for (const [key, { path, container }] of held)
      if (container.kind === "text") {
        const rich = Schema.at(kind, path)?.kind === "rich";
        const [text, marks] = container.text.rendered(rows, seen, rich, work);
        this.#texts.set(key, new Shown(text, marks));
      } else if (container.kind === "list")
        this.#overlays.set(key, container.list.overlay(rows, seen, work));
  }

  #container(path: Path): Held["container"] | undefined {
    return this.#held.get(this.#slot(path))?.container;
  }

  text(path: Path): Prose | undefined {
    return this.#texts.get(this.#slot(path));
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
    const overlay = this.#overlays.get(this.#slot(path));
    if (held?.kind !== "list" || overlay === undefined) return;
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

  sameItem(): boolean {
    return false;
  }
}
