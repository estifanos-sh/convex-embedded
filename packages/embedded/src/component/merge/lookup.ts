import { Tree, NODE, type Named, type TreeRead } from "./tree";

/**
 * Point reads of one arena tree: each key loads the directory node of every stride on its path
 * and the leaf it lands in, each page once however many keys it serves, so a read costs its
 * directory depth and one leaf, never the tree. An update of the same tree takes {@link pages} as
 * held, so a fold that looks keys up before writing them reads each page once.
 */
export class Lookup {
  readonly #nodes = new Map<string, Named[]>();
  readonly #leaves = new Map<string, Map<string, string>>();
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

  async get(key: string): Promise<string | undefined> {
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
        leaf = Tree.leaf(await this.#page(entry.position), entry, this.#paths);
        this.#leaves.set(entry.position, leaf);
      }
      return leaf.get(key);
    }
  }
}
