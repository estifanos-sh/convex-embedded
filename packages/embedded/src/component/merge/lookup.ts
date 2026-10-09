import { Tree, LEAF_BYTES, NODE, RANGES, type Entries, type Named, type TreeRead } from "./tree";

/**
 * Point reads of one arena tree: each key loads the directory node of every stride on its path
 * and the leaf it lands in, each page once however many keys it serves, so a read costs its
 * directory depth and one leaf, never the tree. An update of the same tree takes {@link pages} as
 * held, so a fold that looks keys up before writing them reads each page once.
 */
export class Lookup {
  readonly #nodes = new Map<string, Named[]>();
  readonly #leaves = new Map<string, Entries>();
  readonly #paths = new Map<string, string>();
  readonly #pages = new Map<string, ArrayBuffer>();

  constructor(
    readonly root: string,
    readonly read: TreeRead,
  ) {}

  /** Every page read so far, by position. */
  get pages(): ReadonlyMap<string, ArrayBuffer> {
    return this.#pages;
  }

  async #page(position: string): Promise<ArrayBuffer | undefined> {
    const bytes = (await this.read([[position, position]])).get(position);
    if (bytes !== undefined) this.#pages.set(position, bytes);
    return bytes;
  }

  /**
   * Load the pages every key of `keys` reaches, so a later {@link get} of any of them reads
   * nothing: a stride of the directory a round, then the leaves, each round in at most `RANGES`
   * index ranges joined across the positions the loaded nodes name. A fold looks up keys spread
   * across the whole tree, which one range a page would spend one query each on.
   */
  async load(keys: Iterable<string>): Promise<void> {
    if (this.root === Tree.empty) return;
    const paths = [...new Set(keys)].map((key) => Tree.bits(key, this.#paths));
    for (;;) {
      const nodes = new Map<string, string>();
      const leaves = new Map<string, Named>();
      for (const path of paths) {
        let prefix = "";
        let digest = this.root;
        for (;;) {
          const entries = this.#nodes.get(prefix);
          if (entries === undefined) {
            nodes.set(prefix, digest);
            break;
          }
          const entry = entries.find(({ position }) => path.startsWith(position));
          if (entry === undefined) break;
          if (entry.branch) {
            prefix = entry.position;
            digest = entry.digest;
            continue;
          }
          if (!this.#leaves.has(entry.position)) leaves.set(entry.position, entry);
          break;
        }
      }
      if (nodes.size > 0) {
        const pages = await this.#batch(new Set([...nodes.keys()].map((at) => NODE + at)));
        for (const [prefix, digest] of nodes) {
          this.#nodes.set(prefix, Tree.node(pages.get(NODE + prefix), prefix, digest));
        }
        continue;
      }
      if (leaves.size === 0) return;
      const pages = await this.#batch(new Set(leaves.keys()));
      for (const [position, named] of leaves) {
        this.#leaves.set(position, Tree.leaf(pages.get(position), named));
      }
      return;
    }
  }

  /**
   * The `wanted` pages, read in ranges joined across what the loaded nodes name between them, each
   * leaf and each unread subtree weighed by its bytes, so a join never sweeps a subtree it cannot
   * see.
   */
  async #batch(wanted: ReadonlySet<string>): Promise<ReadonlyMap<string, ArrayBuffer>> {
    const known = new Set(wanted);
    const weights = new Map<string, number>();
    for (const entries of this.#nodes.values()) {
      for (const { branch, position, size } of entries) {
        known.add(branch ? NODE + position : position);
        if (!branch) {
          weights.set(position, size);
          continue;
        }
        weights.set(NODE + position, LEAF_BYTES);
        // An unread subtree's leaves sort after its position: it stands for all of them.
        if (!this.#nodes.has(position)) {
          known.add(position);
          weights.set(position, size);
        }
      }
    }
    const pages = await this.read(Tree.ranges([...known].toSorted(), wanted, RANGES, weights));
    for (const [position, bytes] of pages) this.#pages.set(position, bytes);
    return pages;
  }

  /** The payload `key` (a `Key`) holds. */
  async get(key: string): Promise<Uint8Array | undefined> {
    if (this.root === Tree.empty) return undefined;
    const path = Tree.bits(key, this.#paths);
    let prefix = "";
    let digest = this.root;
    for (;;) {
      let entries = this.#nodes.get(prefix);
      if (entries === undefined) {
        entries = Tree.node(await this.#page(NODE + prefix), prefix, digest);
        this.#nodes.set(prefix, entries);
      }
      const entry = entries.find(({ position }) => path.startsWith(position));
      if (entry === undefined) return undefined;
      if (entry.branch) {
        prefix = entry.position;
        digest = entry.digest;
        continue;
      }
      let leaf = this.#leaves.get(entry.position);
      if (leaf === undefined) {
        leaf = Tree.leaf(await this.#page(entry.position), entry);
        this.#leaves.set(entry.position, leaf);
      }
      return leaf.get(key);
    }
  }
}
