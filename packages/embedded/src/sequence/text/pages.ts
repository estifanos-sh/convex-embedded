/**
 * A text field's visible tree (§2.5, §P3): content-addressed pages,
 * each named by its visible digest (a text field keeps no sidecars, so the digest names the page's
 * whole content). A page closes after an item whose key's level exceeds the page's, so the tree's
 * shape is a function of the visible leaves alone, and an edit rewrites only the pages on its path
 * and the run of pages its boundaries moved: O(changed · log n) pages read, hashed and written.
 * Pages are read and written through the store's port (`store.ts`).
 * `crates/sequence/src/text/pages.rs` is the same, digest for digest and byte for byte.
 */
import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Digest } from "../digest";
import { Id, WRITER, Writer } from "../id";
import type { Pages, Scope } from "../store";
import { Run, Runs } from "./visible";

/** A page's reference to a child page: its digest, its visible scalars and its last key's level. */
export interface Child {
  readonly id: Uint8Array;
  readonly count: number;
  readonly lvl: number;
}

export type Items =
  | { readonly kind: "leaves"; readonly leaves: Run[] }
  | { readonly kind: "children"; readonly children: Child[] };

const hex = (id: Uint8Array): string => Hex.encode(id);

function closed(level: number, items: Items): boolean {
  if (items.kind === "leaves") {
    const last = items.leaves.at(-1);
    return last !== undefined && last.level > level;
  }
  const last = items.children.at(-1);
  return last !== undefined && last.lvl > level;
}

export class Page {
  readonly id: Uint8Array;
  readonly count: number;
  readonly lvl: number;

  constructor(
    readonly level: number,
    readonly items: Items,
  ) {
    if (items.kind === "leaves") {
      this.id = Digest.page(
        level,
        items.leaves.map((leaf) => leaf.digest),
      );
      this.count = items.leaves.reduce((sum, leaf) => sum + leaf.len, 0);
      this.lvl = items.leaves.at(-1)?.level ?? 0;
    } else {
      this.id = Digest.page(
        level,
        items.children.map((child) => child.id),
      );
      this.count = items.children.reduce((sum, child) => sum + child.count, 0);
      this.lvl = items.children.at(-1)?.lvl ?? 0;
    }
  }

  get key(): string {
    return hex(this.id);
  }

  get child(): Child {
    return { id: this.id, count: this.count, lvl: this.lvl };
  }

  /**
   * The page's stored bytes: a leaf page's ids against a per-page writer table, each clock a delta
   * from its writer's previous leaf in the page.
   */
  encode(): Uint8Array {
    return Bytes.encode((out) => {
      out.byte(this.level);
      if (this.items.kind === "leaves") {
        const writers: string[] = [];
        const table: Uint8Array[] = [];
        for (const leaf of this.items.leaves) {
          if (!writers.includes(leaf.first.writer.hex)) {
            writers.push(leaf.first.writer.hex);
            table.push(leaf.first.writer.bytes);
          }
        }
        out.count(table.length);
        for (const writer of table) out.raw(writer);
        out.count(this.items.leaves.length);
        const clocks = table.map(() => 0);
        for (const leaf of this.items.leaves) {
          const index = writers.indexOf(leaf.first.writer.hex);
          out.u32(index);
          out.i64(leaf.first.clock - (clocks[index] ?? 0));
          clocks[index] = leaf.first.clock;
          out.str(leaf.text);
        }
      } else {
        out.count(this.items.children.length);
        for (const child of this.items.children) {
          out.raw(child.id);
          out.u32(child.count);
          out.byte(child.lvl);
        }
      }
    });
  }

  static decode(bytes: Uint8Array): Page {
    const reader = new Reader(bytes);
    const level = reader.byte();
    let page: Page;
    if (level === 0) {
      const writers: Writer[] = [];
      for (let count = reader.count(), at = 0; at < count; at++)
        writers.push(new Writer(reader.take(WRITER).slice()));
      const leaves: Run[] = [];
      const clocks = writers.map(() => 0);
      for (let count = reader.count(), at = 0; at < count; at++) {
        const index = reader.u32();
        const writer = writers[index] ?? reader.refuse("a writer index");
        const clock = (clocks[index] ?? 0) + reader.i64();
        if (!Number.isSafeInteger(clock) || clock < 0)
          reader.refuse("a clock within a safe integer");
        clocks[index] = clock;
        leaves.push(new Run(new Id(writer, clock), reader.str()));
      }
      page = new Page(0, { kind: "leaves", leaves });
    } else {
      const children: Child[] = [];
      for (let count = reader.count(), at = 0; at < count; at++)
        children.push({ id: reader.take(32).slice(), count: reader.u32(), lvl: reader.byte() });
      page = new Page(level, { kind: "children", children });
    }
    reader.finish();
    return page;
  }

  /** Split `items` into pages at `level`, each closing after an item whose level exceeds it. */
  static chunk(level: number, items: Items): Page[] {
    const pages: Page[] = [];
    if (items.kind === "leaves") {
      let open: Run[] = [];
      for (const leaf of items.leaves) {
        open.push(leaf);
        if (leaf.level > level) {
          pages.push(new Page(level, { kind: "leaves", leaves: open }));
          open = [];
        }
      }
      if (open.length > 0) pages.push(new Page(level, { kind: "leaves", leaves: open }));
    } else {
      let open: Child[] = [];
      for (const child of items.children) {
        open.push(child);
        if (child.lvl > level) {
          pages.push(new Page(level, { kind: "children", children: open }));
          open = [];
        }
      }
      if (open.length > 0) pages.push(new Page(level, { kind: "children", children: open }));
    }
    return pages;
  }
}

export interface Top {
  readonly id: Uint8Array;
  readonly level: number;
}

/**
 * A text field's visible tree while it is edited: the pages read and written so far, and the
 * stored pages its edits superseded. It reads a page it does not hold through the store's port.
 */
export class Tree {
  readonly #cache = new Map<string, Page>();
  readonly #written = new Set<string>();
  readonly #superseded = new Map<string, Uint8Array>();
  /** The stored pages loaded. */
  loaded = 0;

  constructor(
    private readonly store: Pages,
    private readonly scope: Scope,
    public top: Top | undefined,
    public count: number,
  ) {}

  get root(): Uint8Array {
    return Digest.text(this.top);
  }

  /**
   * Write the pages the tree reaches that its edits made, and delete the stored pages it no longer
   * reaches.
   */
  async flush(pages: Pages): Promise<void> {
    const { written, dropped } = this.changes();
    for (const page of written)
      await pages.write({ scope: this.scope, id: page.id }, page.encode());
    for (const id of dropped) await pages.delete({ scope: this.scope, id });
  }

  /** The pages written that the tree still reaches, and the stored pages it no longer does. */
  changes(): { written: Page[]; dropped: Uint8Array[] } {
    const written: Page[] = [];
    for (const key of this.#written) {
      const page = this.#cache.get(key);
      if (page !== undefined) written.push(page);
    }
    const dropped = [...this.#superseded]
      .filter(([key]) => !this.#written.has(key))
      .map(([, id]) => id);
    return { written, dropped };
  }

  /** The page named `id`: one the tree holds, or read from the store. */
  async page(id: Uint8Array): Promise<Page> {
    return await this.#page(id);
  }

  async #page(id: Uint8Array): Promise<Page> {
    const key = hex(id);
    const held = this.#cache.get(key);
    if (held !== undefined) return held;
    const bytes = await this.store.read({ scope: this.scope, id });
    if (bytes === undefined) throw new EmbeddedInvariantError("sequence: a page the tree names");
    const page = Page.decode(bytes);
    this.loaded++;
    this.#cache.set(key, page);
    return page;
  }

  #write(page: Page): Child {
    this.#written.add(page.key);
    this.#cache.set(page.key, page);
    return page.child;
  }

  #supersede(page: Page): void {
    if (!this.#written.delete(page.key)) this.#superseded.set(page.key, page.id);
  }

  /** The page at `level` holding scalar `rank` (the last for `rank == count`) and its first rank. */
  async #at(level: number, rank: number): Promise<[Page, number]> {
    if (this.top === undefined)
      throw new EmbeddedInvariantError("sequence: a page of an empty tree");
    let page = await this.#page(this.top.id);
    let start = 0;
    while (page.level > level) {
      if (page.items.kind !== "children")
        throw new EmbeddedInvariantError("sequence: a leaf page above level 0");
      const children = page.items.children;
      let first = start;
      let chosen: Child | undefined;
      for (let at = 0; at < children.length; at++) {
        const child = children[at] as Child;
        if (rank < first + child.count || at + 1 === children.length) {
          chosen = child;
          break;
        }
        first += child.count;
      }
      if (chosen === undefined) throw new EmbeddedInvariantError("sequence: an empty page");
      start = first;
      page = await this.#page(chosen.id);
    }
    return [page, start];
  }

  /** The pages at `level` covering scalars `lo..=hi`, and the ranks they span. */
  async #span(level: number, lo: number, hi: number): Promise<[number, number, Page[]]> {
    const [page, start] = await this.#at(level, lo);
    let end = start + page.count;
    const pages = [page];
    while (end <= hi && end < this.count) {
      const [next] = await this.#at(level, end);
      end += next.count;
      pages.push(next);
    }
    return [start, end, pages];
  }

  /** The scalar at `rank`. */
  async id(rank: number): Promise<Id | undefined> {
    if (rank >= this.count) return undefined;
    const [page, start] = await this.#at(0, rank);
    if (page.items.kind !== "leaves")
      throw new EmbeddedInvariantError("sequence: a child page at level 0");
    return new Runs(page.items.leaves).id(rank - start);
  }

  /** The text of scalars `rank..rank + len`. */
  async text(rank: number, len: number): Promise<string> {
    let out = "";
    let at = rank;
    const end = rank + len;
    while (at < end) {
      const [page, start] = await this.#at(0, at);
      if (page.items.kind !== "leaves")
        throw new EmbeddedInvariantError("sequence: a child page at level 0");
      let first = start;
      for (const leaf of page.items.leaves) {
        const size = leaf.len;
        const from = Math.max(at, first);
        const to = Math.min(end, first + size);
        if (from < to)
          out += Array.from(leaf.text)
            .slice(from - first, to - first)
            .join("");
        first += size;
      }
      at = start + page.count;
    }
    return out;
  }

  /**
   * The leaf pages from the one holding scalar `from`, in visible order: at most `limit`, and
   * no more once they encode to `bytes`.
   */
  async pages(
    from = 0,
    limit = Number.POSITIVE_INFINITY,
    bytes = Number.POSITIVE_INFINITY,
  ): Promise<Page[]> {
    const out: Page[] = [];
    let at = from;
    let size = 0;
    while (at < this.count && out.length < limit && size < bytes) {
      const [page, start] = await this.#at(0, at);
      out.push(page);
      size += page.encode().length;
      at = start + page.count;
    }
    return out;
  }

  /** Replace scalars `lo..hi` with `runs`, placed at `lo`. */
  async replace(lo: number, hi: number, runs: readonly Run[]): Promise<void> {
    const inserted = runs.reduce((sum, run) => sum + run.len, 0);
    const total = this.count;
    if (this.top === undefined) {
      this.count = inserted;
      await this.#settle(0, Page.chunk(0, { kind: "leaves", leaves: Runs.leaves(runs) }));
      return;
    }
    const top = this.top.level;
    // The leaves either side of the edit join into it where they continue it.
    let [a, b, pages] = await this.#span(0, Math.max(lo - 1, 0), Math.min(hi, total - 1));
    const region = new Runs([]);
    for (const page of pages) {
      this.#supersede(page);
      if (page.items.kind === "leaves")
        for (const leaf of page.items.leaves) region.runs.push(new Run(leaf.first, leaf.text));
    }
    region.delete(lo - a, hi - lo);
    let at = lo - a;
    for (const run of runs) {
      region.insert(at, run.first, run.text);
      at += run.len;
    }
    let items: Items = { kind: "leaves", leaves: Runs.leaves(region.runs) };
    for (let level = 0; ; level++) {
      while (!closed(level, items) && b < total) {
        const [page] = await this.#at(level, b);
        this.#supersede(page);
        b += page.count;
        if (items.kind === "leaves" && page.items.kind === "leaves")
          items.leaves.push(...page.items.leaves);
        else if (items.kind === "children" && page.items.kind === "children")
          items.children.push(...page.items.children);
        else throw new EmbeddedInvariantError("sequence: pages of two kinds at one level");
      }
      const fresh = Page.chunk(level, items);
      if (level === top) {
        this.count = total - (hi - lo) + inserted;
        await this.#settle(level, fresh);
        return;
      }
      const [pa, pb, parents] = await this.#span(level + 1, a, b - 1);
      const children: Child[] = [];
      let placed = false;
      let pos = pa;
      for (const parent of parents) {
        this.#supersede(parent);
        if (parent.items.kind !== "children")
          throw new EmbeddedInvariantError("sequence: a leaf page above level 0");
        for (const child of parent.items.children) {
          if (pos < a || pos >= b) children.push(child);
          else if (!placed) {
            placed = true;
            for (const page of fresh) children.push(page.child);
          }
          pos += child.count;
        }
      }
      for (const page of fresh) this.#write(page);
      items = { kind: "children", children };
      a = pa;
      b = pb;
    }
  }

  /**
   * Make `pages`, the whole of the old top's level, the tree: grow while a level's pages do not
   * form one unclosed page, then drop single-child tops a lower level stands for.
   */
  async #settle(from: number, made: Page[]): Promise<void> {
    let level = from;
    let pages = made;
    let top: Uint8Array;
    for (;;) {
      if (pages.length === 0) {
        this.top = undefined;
        return;
      }
      const only = pages[0] as Page;
      if (pages.length === 1 && only.lvl <= level) {
        top = this.#write(only).id;
        break;
      }
      const children = pages.map((page) => this.#write(page));
      level++;
      pages = Page.chunk(level, { kind: "children", children });
    }
    while (level > 0) {
      const page = await this.#page(top);
      if (page.items.kind !== "children" || page.items.children.length !== 1) break;
      const only = page.items.children[0] as Child;
      if (only.lvl >= level) break;
      this.#supersede(page);
      top = only.id;
      level--;
    }
    this.top = { id: top, level };
  }
}
