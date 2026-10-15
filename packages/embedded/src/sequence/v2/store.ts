/**
 * The page store's port (architecture v2 D13, §8.4): the persistence boundary. A container's order
 * and view trees live in memory, linked by handle and by pointer, and a write changes them in
 * place; at a batch end, a feed page or a snapshot, the trees write the nodes they changed as rows
 * at their tree position, one version a write. A parent page names its children's exact keys, so
 * a reader follows keys and a version is a root. `Memory` is the in-memory adapter the harnesses
 * run on. `crates/sequence/src/v2/store.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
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

  static view(this: void, page: Page): ViewPage {
    if (page.tree !== "view")
      throw new EmbeddedInvariantError("sequence: a view key names an order page");
    return page;
  }
}

export interface Nodes {
  read(key: Key): Page;
  /** Write a new version of the page's position. */
  write(page: Page): Key;
  /** A row the roots written from now on no longer reach: collected once no retained root reads it. */
  retire(key: Key): void;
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
   * (D13: collection below the oldest retained root).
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

  write(page: Page): Key {
    const key = new Key(page.position, this.#version);
    this.writes += 1;
    this.#rows.set(key.key, page);
    return key;
  }

  retire(key: Key): void {
    // A row this version wrote is no retained root's.
    if (key.version === this.#version) this.#rows.delete(key.key);
    else this.#retired.push([key, this.#version]);
  }
}
