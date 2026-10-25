/**
 * The head as the deployment holds it, beside the race's in-memory head (`walker/v2.ts`): persisted
 * at seeded batch ends into a page store, reopened from its tops with every page unloaded, and each
 * placement run on a clone and run again once the page it signalled for is loaded (the component's
 * loop). Its `ids` are kept as the component keeps them: each order leaf page written files its
 * runs' first ids under its position, and a leaf retired drops them. Every op it places and every
 * root it reads must equal the in-memory head's.
 */
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { Id } from "../../src/sequence/id";
import { Starts } from "../../src/sequence/starts";
import {
  type Key,
  type Locator,
  Memory,
  Need,
  type Nodes,
  type Page,
  Pages,
  type Position,
} from "../../src/sequence/v2/store";
import { type Roots, Text } from "../../src/sequence/v2/text";
import { Hashes } from "../../src/sequence/v2/view";

/** One `ids` row: a run's first clock and length, and its leaf's position. */
interface Row {
  readonly writer: string;
  readonly clock: number;
  readonly len: number;
  readonly position: Position;
}

/** The page store with the head's rows by position and the `ids` over its order leaves. */
class Rows implements Nodes, Locator {
  readonly memory = new Memory();
  /** The head's row at each position. */
  readonly head = new Map<string, Key>();
  /** The rows a position filed and no later write of it unfiled, by number. */
  readonly #rows = new Map<number, Row>();
  #next = 0;
  readonly #writers = new Map<string, Starts>();
  /** The rows each leaf position filed. */
  readonly #filed = new Map<string, number[]>();

  read(key: Key): Page {
    return this.memory.read(key);
  }

  held(key: Key): Page | undefined {
    return this.memory.held(key);
  }

  write(page: Page): Key {
    const key = this.memory.write(page);
    this.head.set(page.position.key, key);
    if (page.tree === "order" && page.body.kind === "leaf") {
      this.#unfile(page.position.key);
      const filed: number[] = [];
      for (const run of page.body.runs) {
        const row = this.#next++;
        const writer = run.first.writer.hex;
        this.#rows.set(row, {
          writer,
          clock: run.first.clock,
          len: run.len,
          position: page.position,
        });
        let starts = this.#writers.get(writer);
        if (starts === undefined) this.#writers.set(writer, (starts = new Starts()));
        starts.set(run.first.clock, row);
        filed.push(row);
      }
      this.#filed.set(page.position.key, filed);
    }
    return key;
  }

  /** Drop the rows a position filed that no later write filed over. */
  #unfile(position: string): void {
    for (const at of this.#filed.get(position) ?? []) {
      const row = this.#rows.get(at);
      if (row === undefined) continue;
      this.#rows.delete(at);
      const starts = this.#writers.get(row.writer);
      if (starts?.floor(row.clock) === at) starts.unfile(row.clock, row.clock);
    }
    this.#filed.delete(position);
  }

  retire(key: Key): void {
    const position = key.position.key;
    if (this.head.get(position)?.key === key.key) {
      this.head.delete(position);
      this.#unfile(position);
    }
    this.memory.retire(key);
  }

  drop(key: Key): void {
    const page = this.read(key);
    const children = new Map<string, Key>();
    if (page.tree === "order" && page.body.kind === "branch")
      for (const child of page.body.children) children.set(child.key.key, child.key);
    if (page.tree !== "order")
      for (const item of page.items)
        if (item.node.kind === "page") children.set(item.node.key.key, item.node.key);
    for (const child of children.values()) this.drop(child);
    this.retire(key);
  }

  leaf(_container: number, id: Id): Position | undefined {
    const at = this.#writers.get(id.writer.hex)?.floor(id.clock);
    const row = at === undefined ? undefined : this.#rows.get(at);
    return row !== undefined && id.clock < row.clock + row.len ? row.position : undefined;
  }

  /** The head's row at `position`. */
  at(position: Position): Key {
    const key = this.head.get(position.key);
    if (key === undefined) throw new EmbeddedInvariantError("lazy: no head row at a position");
    return key;
  }
}

export class Shadow {
  readonly #rows: Rows;
  text: Text;
  /** Pages loaded, and by tree. */
  loads = 0;
  readonly trees = new Map<string, number>();
  /** Placements run again after a load. */
  reruns = 0;

  constructor(
    private readonly rich: boolean,
    rows = new Rows(),
  ) {
    this.#rows = rows;
    this.text = rich ? Text.rich(0, rows) : new Text(0, rows);
  }

  /** A text opened from this one's store at its last tops, every page unloaded. */
  fork(roots: Roots): Shadow {
    const fork = new Shadow(this.rich, this.#rows);
    fork.text = Text.open(
      0,
      roots,
      [...this.text.overrides],
      [...this.text.marks],
      this.rich,
      this.#rows,
    );
    return fork;
  }

  /** The page store, which a cut's pages are read back from. */
  get store(): Nodes {
    return this.#rows;
  }

  /** Run `work` on a clone of the text, loading what it signals for and running it again. */
  run<T>(work: (text: Text) => T): T {
    let last: string | undefined;
    for (;;) {
      const trial = this.text.clone();
      try {
        const out = work(trial);
        this.text = trial;
        return out;
      } catch (error) {
        const need = Need.decode(error);
        if (need === undefined) throw error;
        const named = `${need.kind} ${need.key?.key ?? need.position.key}`;
        if (named === last) throw new EmbeddedInvariantError(`lazy: ${named} asked for again`);
        last = named;
        this.reruns += 1;
        this.#load(need);
      }
    }
  }

  #load(need: Need): void {
    const rows = this.#rows;
    if (need.key !== undefined) {
      this.loads += 1;
      const tree = need.key.position.tree;
      this.trees.set(tree, (this.trees.get(tree) ?? 0) + 1);
      this.text.load(rows.read(need.key), need.key);
      return;
    }
    const chain: (readonly [Page, Key])[] = [];
    let position: Position | undefined = need.position;
    while (position !== undefined && !this.text.knows(position)) {
      const key = rows.at(position);
      const page = Pages.order(rows.read(key));
      chain.push([page, key]);
      position = page.parent;
    }
    for (let at = chain.length - 1; at >= 0; at--) {
      const [page, key] = chain[at] as readonly [Page, Key];
      this.loads += 1;
      this.trees.set("order", (this.trees.get("order") ?? 0) + 1);
      this.text.load(page, key);
    }
  }

  /** Persist the head at `seq` and open it again from its tops, every page unloaded. */
  reopen(seq: number): Roots {
    const rows = this.#rows;
    rows.memory.stamp(seq);
    const roots = this.run((text) => text.persist(rows, new Hashes()));
    rows.memory.collect(seq);
    const text = this.text;
    this.text = Text.open(0, roots, [...text.overrides], [...text.marks], this.rich, rows);
    return roots;
  }
}
