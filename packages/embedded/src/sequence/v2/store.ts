/**
 * The page store's port ({@link PagesLaw}): the persistence boundary. A container's order and
 * view trees live in memory, linked by handle and by pointer, and a write changes them in place; at
 * a batch end, a feed page or a snapshot, the trees write the nodes they changed as rows at their
 * tree position, one version a write. A parent page names its children's exact keys, so a reader
 * follows keys and a version is a root. `Memory` is the in-memory adapter the harnesses run on.
 * `crates/sequence/src/v2/store.rs` is the same.
 */
import { EmbeddedInvariantError, EmbeddedUnloadedError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";
import { Codec } from "./codec";
import type { OrderPage } from "./order";
import type { ViewPage } from "./view";
import type { Pages as PagesLaw } from "../../../../../docs/spec/storage/component/versions.md";
import type { Retained } from "../../../../../docs/spec/fields/floor.yaml";

/**
 * A page's tree: a container's order, its view, a rich text's mark view, a field's directory, or a
 * rich text's starts (the mark view's stretches by key, `v2/marks.ts`).
 */
export type Tree = "order" | "view" | "marks" | "directory" | "starts";

const TREES: readonly Tree[] = ["order", "view", "marks", "directory", "starts"];

/**
 * A node's place: its tree, its container (a handle the field numbers its containers by), its
 * level, and its anchor, an item (order) or a leaf key (view) its subtree holds and no other node
 * of its level does.
 */
export class Position {
  readonly key: string;

  constructor(
    readonly tree: Tree,
    readonly container: number,
    readonly level: number,
    readonly anchor: Uint8Array,
  ) {
    this.key = `${tree}:${container}:${level}:${String.fromCharCode(...anchor)}`;
  }

  equals(other: Position | undefined): boolean {
    return other !== undefined && this.key === other.key;
  }

  /** `u8(tree) u32(container) u8(level) lp(anchor)`. */
  write(out: Bytes): void {
    out.byte(TREES.indexOf(this.tree));
    out.u32(this.container);
    out.byte(this.level);
    out.bytes(this.anchor);
  }

  static read(reader: Reader): Position {
    const tree = TREES[reader.tag(5)] as Tree;
    const container = reader.u32();
    const level = reader.byte();
    return new Position(tree, container, level, reader.bytes().slice());
  }
}

/** One version of a node: its position and the version that wrote it. */
export class Key {
  readonly key: string;

  constructor(
    readonly position: Position,
    readonly version: number,
  ) {
    this.key = `${position.key}@${version}`;
  }

  /** `position u64(version)`. */
  write(out: Bytes): void {
    this.position.write(out);
    out.count(this.version);
  }

  static read(reader: Reader): Key {
    const position = Position.read(reader);
    return new Key(position, Codec.number(reader, "a version"));
  }
}

export type Page = OrderPage | ViewPage;

/**
 * Bytes a stored page holds about, once grouped: consecutive sibling leaves (order leaves, view
 * level-0 pages) share a page up to this many bytes, so a version is tens to hundreds of pages
 * even near the value bound, while each leaf in memory stays as small as a write wants it.
 */
export const BUDGET = 24 * 1024;

/**
 * A descent a reader goes on with past the pages a need names, a level a round, without running
 * the work that raised it again: the view it steps through and the leaves it steps to (none: all).
 * The view's unloaded blocks are the ones its version holds, so a page the reader loads into the
 * version fills them here too.
 */
export interface Descent {
  readonly view: { unloadedAt(leaves: readonly number[]): Key[]; unread(): Key[] };
  readonly leaves?: readonly number[];
}

/**
 * What a read of a tree a version opened lazily must load before it can go on: the page at an exact
 * key, with the others its step reads at the same depth (`also`) and the descents that go on below
 * them (`descents`), or the order leaf a `Locator` placed an id in, which the tree does not reach
 * yet (load the head's row there and each `parent` above it up to a position the text `knows`, top
 * down).
 */
export class Need {
  private constructor(
    readonly kind: "page" | "leaf",
    readonly position: Position,
    readonly key: Key | undefined,
    readonly also: readonly Key[] = [],
    readonly descents: readonly Descent[] = [],
  ) {}

  static page(
    this: void,
    key: Key,
    also: readonly Key[] = [],
    descents: readonly Descent[] = [],
  ): Need {
    return new Need("page", key.position, key, also, descents);
  }

  static leaf(this: void, position: Position): Need {
    return new Need("leaf", position, undefined);
  }

  /** The need a tree's `EmbeddedUnloadedError` carries, or `undefined` for any other error. */
  static decode(this: void, error: unknown): Need | undefined {
    return error instanceof EmbeddedUnloadedError && error.need instanceof Need
      ? error.need
      : undefined;
  }
}

/**
 * Where the head's order stores an id: the position of the leaf page holding the run that contains
 * it (the deployment's `ids`), for an id no leaf the tree has loaded holds.
 */
export interface Locator {
  leaf(container: number, id: Id): Position | undefined;
}

export class Pages {
  static order(this: void, page: Page): OrderPage {
    if (page.tree !== "order")
      throw new EmbeddedInvariantError("sequence: an order key names a view page");
    return page;
  }

  static view(this: void, page: Page): ViewPage {
    if (page.tree !== "view")
      throw new EmbeddedInvariantError("sequence: a view key names an order page");
    return page;
  }

  /** The keys a page names below it. */
  static children(this: void, page: Page): Key[] {
    if (page.tree === "order")
      return page.body.kind === "branch" ? page.body.children.map((child) => child.key) : [];
    const out: Key[] = [];
    for (const item of page.items) if (item.node.kind === "page") out.push(item.node.key);
    return out;
  }

  /**
   * Every page `tops` reach that `nodes` holds read already, a level at a time from the tops, each
   * handed to `load`: what a tree opened in part takes without a read.
   */
  static held(
    this: void,
    nodes: Nodes,
    tops: readonly Key[],
    load: (page: Page, key: Key) => void,
  ): void {
    let level = tops;
    while (level.length > 0) {
      const next: Key[] = [];
      for (const key of level) {
        const page = nodes.held(key);
        if (page === undefined) continue;
        load(page, key);
        next.push(...Pages.children(page));
      }
      level = next;
    }
  }

  /** Every page `tops` reach, read through `nodes` a level at a time, each handed to `load`. */
  static walk(
    this: void,
    nodes: Nodes,
    tops: readonly Key[],
    load: (page: Page, key: Key) => void,
  ): void {
    let level = tops;
    while (level.length > 0) {
      const next: Key[] = [];
      for (const key of level) {
        const page = nodes.read(key);
        load(page, key);
        next.push(...Pages.children(page));
      }
      level = next;
    }
  }
}

export interface Nodes {
  read(key: Key): Page;
  /** The page at `key` when it has been read already, else none: it reads nothing. */
  held(key: Key): Page | undefined;
  /** Write a new version of the page's position. */
  write(page: Page): Key;
  /** A row the roots written from now on no longer reach: collected once no retained root reads it. */
  retire(key: Key): void;
  /**
   * A subtree the tree stopped holding without loading it: the row at `key` and every row under
   * it, retired as `retire` retires one.
   */
  drop(key: Key): void;
}

/** Pages held in memory, every version kept until collected. */
export class Memory implements Nodes {
  readonly #rows = new Map<string, Page>();
  #version = 0;
  /** Rows the trees stopped reaching, with the version that dropped them (their `until`). */
  #retired: (readonly [Key, number])[] = [];
  #reads = 0;
  writes = 0;

  /** The version every later write is stamped with. */
  stamp(version: number): void {
    this.#version = version;
  }

  /** Pages read and written so far. */
  get counts(): readonly [number, number] {
    return [this.#reads, this.writes];
  }

  get rows(): number {
    return this.#rows.size;
  }

  /**
   * Delete the rows retired at or below `floor`, which no version a reader may still hold reads
   * ({@link Retained}).
   */
  collect(floor: number): void {
    this.#retired = this.#retired.filter(([key, until]) => {
      if (until > floor) return true;
      this.#rows.delete(key.key);
      return false;
    });
  }

  read(key: Key): Page {
    this.#reads += 1;
    const page = this.#rows.get(key.key);
    if (page === undefined)
      throw new EmbeddedInvariantError(`sequence: the page store failed: no node at ${key.key}`);
    return page;
  }

  held(key: Key): Page | undefined {
    return this.#rows.get(key.key);
  }

  write(page: Page): Key {
    const key = new Key(page.position, this.#version);
    this.writes += 1;
    this.#rows.set(key.key, page);
    return key;
  }

  drop(key: Key): void {
    const page = this.read(key);
    // A group's leaves share their page's key, so each child page is dropped once.
    const children = new Map<string, Key>();
    if (page.tree === "order" && page.body.kind === "branch")
      for (const child of page.body.children) children.set(child.key.key, child.key);
    if (page.tree !== "order")
      for (const item of page.items)
        if (item.node.kind === "page") children.set(item.node.key.key, item.node.key);
    for (const child of children.values()) this.drop(child);
    this.retire(key);
  }

  retire(key: Key): void {
    // A row this version wrote is no retained root's.
    if (key.version === this.#version) this.#rows.delete(key.key);
    else this.#retired.push([key, this.#version]);
  }
}
