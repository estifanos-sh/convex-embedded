/**
 * A container's pages held in its directory entry ({@link InlineLaw}): while a container's
 * level-0 pages hold at most `BUDGET` bytes, its trees persist into the entry that files its tops,
 * and the directory's own grouping packs those entries into its rows, so a field of many small
 * containers is as many rows as its bytes fill, not one a container. Past it, the container's trees
 * take rows of their own. An entry holds every page its trees reach, written whole each time the
 * container changes, so its pages stand on nothing a clone of the field shares:
 * `count (key lp(page))*` in key order. `crates/sequence/src/v2/inline.rs` is the same.
 */
import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Codec } from "./codec";
import { OrderPage } from "./order";
import { BUDGET, Key, type Nodes, type Page, Pages } from "./store";
import { ViewPage } from "./view";
import type { Inline as InlineLaw } from "../../../../../docs/spec/storage/component/trees.md";

/** A held page: its key, the page, and its key's and the page's bytes. */
interface Held {
  readonly key: Key;
  readonly page: Page;
  readonly name: Uint8Array;
  readonly bytes: Uint8Array;
}

/** A container's trees, as `Inline.persist` measures and releases them. */
export interface Trees {
  /** The bytes its level-0 pages encode to, counted until they pass `limit`. */
  content(limit: number): number;
  /**
   * Forget every row its pages stand in, retiring each in `into` when given, its pages remade apart
   * from any a clone shares: the next persist writes every page.
   */
  forget(into: Nodes | undefined): void;
}

const compare = (a: Uint8Array, b: Uint8Array): number => {
  const length = Math.min(a.length, b.length);
  for (let at = 0; at < length; at++)
    if (a[at] !== b[at]) return (a[at] as number) - (b[at] as number);
  return a.length - b.length;
};

export class Inline implements Nodes {
  readonly #pages = new Map<string, Held>();

  /**
   * Persist `trees` through `persist`: into an entry of their own, every page written, while their
   * level-0 pages hold at most `BUDGET` bytes, else into `nodes`. `held` says whether the
   * container's pages were its entry's; one whose pages were rows retires them in `nodes` as it
   * moves into its entry.
   */
  static persist<T>(
    this: void,
    nodes: Nodes,
    held: boolean,
    trees: Trees,
    persist: (into: Nodes) => T,
  ): readonly [T, Inline | undefined] {
    if (trees.content(BUDGET) <= BUDGET) {
      trees.forget(held ? undefined : nodes);
      const into = new Inline();
      return [persist(into), into];
    }
    if (held) trees.forget(undefined);
    return [persist(nodes), undefined];
  }

  read(key: Key): Page {
    const held = this.#pages.get(key.key);
    if (held === undefined)
      throw new EmbeddedInvariantError(`sequence: an entry holds no page at ${key.key}`);
    return held.page;
  }

  held(key: Key): Page | undefined {
    return this.#pages.get(key.key)?.page;
  }

  write(page: Page): Key {
    const key = new Key(page.position, 0);
    this.#pages.set(key.key, {
      key,
      page,
      name: Bytes.encode((out) => key.write(out)),
      bytes: page.encode(),
    });
    return key;
  }

  retire(key: Key): void {
    this.#pages.delete(key.key);
  }

  drop(key: Key): void {
    const held = this.#pages.get(key.key);
    if (held === undefined) return;
    this.#pages.delete(key.key);
    for (const child of Pages.children(held.page)) this.drop(child);
  }

  /** `count (key lp(page))*`, in key order: none for a container whose pages are rows. */
  static write(this: void, out: Bytes, inline: Inline | undefined): void {
    const pages = [...(inline === undefined ? [] : inline.#pages.values())].sort((a, b) =>
      compare(a.name, b.name),
    );
    out.count(pages.length);
    for (const held of pages) {
      out.raw(held.name);
      out.bytes(held.bytes);
    }
  }

  /** Whether an entry holds pages, its count read and the pages left unread. */
  static holds(this: void, reader: Reader): boolean {
    return Codec.number(reader, "an entry's pages") > 0;
  }

  static read(this: void, reader: Reader): Inline | undefined {
    const count = Codec.number(reader, "an entry's pages");
    if (count === 0) return undefined;
    const inline = new Inline();
    for (let at = 0; at < count; at++) {
      const start = reader.rest;
      const key = Key.read(reader);
      const name = start.subarray(0, start.length - reader.rest.length).slice();
      const bytes = reader.bytes().slice();
      const page = key.position.tree === "order" ? OrderPage.decode(bytes) : ViewPage.decode(bytes);
      inline.#pages.set(key.key, { key, page, name, bytes });
    }
    return inline;
  }
}
