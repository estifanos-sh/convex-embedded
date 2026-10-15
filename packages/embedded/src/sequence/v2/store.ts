/**
 * The page store's port (architecture v2 D13, §8.4): every node of a container's order and view
 * trees is a row at its tree position, one version a write. A parent names its children's exact
 * keys, so a reader follows keys and a version is a root; `current` answers the newest row of a
 * position, which only the head's upward walks read; the id index (`ids`) maps each id-contiguous
 * piece to the order leaf holding it, at the head only. `Memory` is the in-memory adapter the
 * harnesses and the race run on, and `Layer` a writer's fold space over another store, read
 * through where it wrote nothing. `crates/sequence/src/v2/store.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import type { Id } from "../id";
import { Codec } from "./codec";
import type { OrderPage } from "./order";
import type { ViewPage } from "./view";

export type Tree = "order" | "view";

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
    out.byte(this.tree === "order" ? 0 : 1);
    out.u32(this.container);
    out.byte(this.level);
    out.bytes(this.anchor);
  }

  static read(reader: Reader): Position {
    const tree: Tree = reader.tag(2) === 0 ? "order" : "view";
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

export class Pages {
  static order(this: void, page: Page): OrderPage {
    if (page.tree !== "order")
      throw new EmbeddedInvariantError("sequence: an order key names a view page");
    return page;
  }

  /** A page a writer may change, its own runs and children: what Rust's `Page::owned` copies. */
  static copy(this: void, page: Page): Page {
    return page.clone();
  }

  static view(this: void, page: Page): ViewPage {
    if (page.tree !== "view")
      throw new EmbeddedInvariantError("sequence: a view key names an order page");
    return page;
  }
}

export interface Nodes {
  read(key: Key): Page;
  /**
   * The node at `key` for a writer that will replace it, owned: the store's own row, taken out,
   * when no root but the one being rewritten reads it, so the writer changes it in place; a copy
   * otherwise.
   */
  take(key: Key): Page;
  /**
   * A subtree the head no longer reaches, its root at `key`: collected once no retained root reads
   * it, walked then, a node at a time.
   */
  retire(key: Key): void;
  /** Write a new version of the page's position. */
  write(page: Page): Key;
  current(position: Position): Key | undefined;
  /** The order leaf holding `id`. */
  piece(container: number, id: Id): Position | undefined;
  /** File ids `first..first + len` under `leaf`. */
  index(container: number, first: Id, len: number, leaf: Position): void;
  unindex(container: number, first: Id, len: number): void;
}

/** Ids `first..first + len` of one writer, and the leaf filed for them (none once unindexed). */
interface Piece {
  readonly first: number;
  readonly len: number;
  readonly leaf: Position | undefined;
}

/** Pieces by container and writer, each list in clock order. */
type Pieces = Map<string, Piece[]>;

/** Nodes held in memory, every version kept. */
export class Memory implements Nodes {
  readonly #rows = new Map<string, Page>();
  readonly #current = new Map<string, number>();
  readonly pieces: Pieces = new Map();
  #version = 0;
  /** Rows a writer replaced, with the version that replaced them (their `until`). */
  #superseded: (readonly [Key, number])[] = [];
  /** Subtrees the head stopped reaching, with the version that dropped them. */
  #orphans: (readonly [Key, number])[] = [];
  #reads = 0;
  writes = 0;

  constructor(
    /**
     * Whether the head is the only root anything reads (a device's canonical state, a fold's
     * space): then a writer changes a row in place, and no version is kept.
     */
    private readonly exclusive = false,
  ) {}

  /** A store whose head is the only root: rows a write replaces are not kept. */
  static exclusive(): Memory {
    return new Memory(true);
  }

  /** The version every later write is stamped with. */
  stamp(version: number): void {
    this.#version = version;
  }

  /** Nodes read and written so far. */
  get counts(): readonly [number, number] {
    return [this.#reads, this.writes];
  }

  /** Take a node another store holds as this one's row for its position. */
  adopt(key: Key, page: Page): void {
    this.#current.set(key.position.key, key.version);
    this.#rows.set(key.key, page);
  }

  get rows(): number {
    return this.#rows.size;
  }

  /** The row at `key`, read without counting. */
  row(key: Key): Page | undefined {
    return this.#rows.get(key.key);
  }

  /** Whether the store holds a row at `key`. */
  holds(key: Key): boolean {
    return this.#rows.has(key.key);
  }

  /**
   * Delete the rows replaced at or below `floor`, and the subtrees dropped at or below it, which no
   * version a reader may still hold reads (D13: collection below the oldest retained root). Every
   * row left is a node some root at or past `floor` reaches.
   */
  collect(floor: number): void {
    this.#superseded = this.#superseded.filter(([key, until]) => {
      if (until > floor) return true;
      this.#rows.delete(key.key);
      return false;
    });
    const dropped: Key[] = [];
    this.#orphans = this.#orphans.filter(([key, until]) => {
      if (until > floor) return true;
      dropped.push(key);
      return false;
    });
    for (;;) {
      const key = dropped.pop();
      if (key === undefined) return;
      const page = this.#rows.get(key.key);
      if (page === undefined) continue;
      this.#rows.delete(key.key);
      if (this.#current.get(key.position.key) === key.version)
        this.#current.delete(key.position.key);
      if (page.tree === "view") {
        for (const item of page.items) if (item.node.kind === "page") dropped.push(item.node.key);
      } else if (page.body.kind === "branch")
        for (const child of page.body.children) dropped.push(child.key);
    }
  }

  /** The leaf filed for `id` (`{ leaf: undefined }` once unindexed), or nothing filed. */
  static covering(
    this: void,
    pieces: Pieces,
    container: number,
    id: Id,
  ): { readonly leaf: Position | undefined } | undefined {
    const list = pieces.get(`${container}:${id.writer.hex}`);
    if (list === undefined) return undefined;
    const at = Memory.#floor(list, id.clock);
    const piece = list[at];
    if (piece === undefined || id.clock >= piece.first + piece.len) return undefined;
    return { leaf: piece.leaf };
  }

  /** The index of the last piece starting at or before `clock`, or -1. */
  static #floor(this: void, list: readonly Piece[], clock: number): number {
    let low = 0;
    let high = list.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((list[middle]?.first ?? 0) <= clock) low = middle + 1;
      else high = middle;
    }
    return low - 1;
  }

  /** Set ids `first..first + len` to `leaf`, cutting whatever pieces they overlap. */
  static file(
    this: void,
    pieces: Pieces,
    container: number,
    first: Id,
    len: number,
    leaf: Position | undefined,
  ): void {
    const name = `${container}:${first.writer.hex}`;
    let list = pieces.get(name);
    if (list === undefined) {
      list = [];
      pieces.set(name, list);
    }
    const start = first.clock;
    const end = start + len;
    let from = Memory.#floor(list, start);
    const before = list[from];
    if (from < 0 || before === undefined || before.first + before.len <= start) from += 1;
    let to = from;
    while (to < list.length && (list[to]?.first ?? end) < end) to += 1;
    const replaced: Piece[] = [];
    const head = list[from];
    if (head !== undefined && from < to && head.first < start)
      replaced.push({ first: head.first, len: start - head.first, leaf: head.leaf });
    replaced.push({ first: start, len, leaf });
    const tail = list[to - 1];
    if (tail !== undefined && from < to && tail.first + tail.len > end)
      replaced.push({ first: end, len: tail.first + tail.len - end, leaf: tail.leaf });
    list.splice(from, to - from, ...replaced);
  }

  read(key: Key): Page {
    this.#reads += 1;
    const page = this.#rows.get(key.key);
    if (page === undefined)
      throw new EmbeddedInvariantError(`sequence: the page store failed: no node at ${key.key}`);
    return page;
  }

  take(key: Key): Page {
    if (this.#current.get(key.position.key) === key.version) this.#current.delete(key.position.key);
    // A row this version wrote is no retained root's, nor is any row of an exclusive store.
    if (!this.exclusive && key.version !== this.#version) {
      this.#superseded.push([key, this.#version]);
      return Pages.copy(this.read(key));
    }
    this.#reads += 1;
    const page = this.#rows.get(key.key);
    if (page === undefined)
      throw new EmbeddedInvariantError(`sequence: the page store failed: no node at ${key.key}`);
    this.#rows.delete(key.key);
    return page;
  }

  retire(key: Key): void {
    this.#orphans.push([key, this.#version]);
  }

  write(page: Page): Key {
    const key = new Key(page.position, this.#version);
    this.writes += 1;
    this.#current.set(key.position.key, this.#version);
    this.#rows.set(key.key, page);
    return key;
  }

  current(position: Position): Key | undefined {
    const version = this.#current.get(position.key);
    return version === undefined ? undefined : new Key(position, version);
  }

  piece(container: number, id: Id): Position | undefined {
    return Memory.covering(this.pieces, container, id)?.leaf;
  }

  index(container: number, first: Id, len: number, leaf: Position): void {
    Memory.file(this.pieces, container, first, len, leaf);
  }

  unindex(container: number, first: Id, len: number): void {
    Memory.file(this.pieces, container, first, len, undefined);
  }
}

/** A fold's space over a base store: what it writes stays in its own rows and index. */
export class Layer implements Nodes {
  readonly #top = Memory.exclusive();

  constructor(
    private readonly base: Nodes,
    version: number,
  ) {
    this.#top.stamp(version);
  }

  /** The nodes the fold wrote. */
  get written(): number {
    return this.#top.writes;
  }

  read(key: Key): Page {
    return this.#top.row(key) ?? this.base.read(key);
  }

  take(key: Key): Page {
    return this.#top.holds(key) ? this.#top.take(key) : Pages.copy(this.base.read(key));
  }

  retire(key: Key): void {
    if (this.#top.holds(key)) this.#top.retire(key);
  }

  write(page: Page): Key {
    return this.#top.write(page);
  }

  current(position: Position): Key | undefined {
    return this.#top.current(position) ?? this.base.current(position);
  }

  piece(container: number, id: Id): Position | undefined {
    const filed = Memory.covering(this.#top.pieces, container, id);
    return filed === undefined ? this.base.piece(container, id) : filed.leaf;
  }

  index(container: number, first: Id, len: number, leaf: Position): void {
    this.#top.index(container, first, len, leaf);
  }

  unindex(container: number, first: Id, len: number): void {
    this.#top.unindex(container, first, len);
  }
}
