import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Pages, StoreKey } from "../../sequence/store";
import type { Id, QueryCtx } from "../server";
import { Bytes } from "./bytes";

/**
 * The engine's page store (`sequence/store.ts`) over the component's `treePages`, for one field's
 * tree: a page is a document keyed by its field and id, except the tree's top page, which is held
 * inline in the head or snapshot row that names it (`head`), since every edit rewrites it.
 */
export class TreePages implements Pages {
  /** The document of each stored page this call read, by its hex id. */
  readonly loaded = new Map<string, Id<"treePages">>();

  constructor(
    protected readonly db: QueryCtx["db"],
    protected readonly field: string,
    private readonly head: ArrayBuffer | undefined,
    private readonly top: Uint8Array | undefined,
  ) {}

  async read(key: StoreKey): Promise<Uint8Array | undefined> {
    if (this.head !== undefined && this.top !== undefined && Bytes.equal(key.id, this.top))
      return Bytes.of(this.head);
    const page = await this.find(key.id);
    if (page === null) return undefined;
    this.loaded.set(Hex.encode(key.id), page._id);
    return Bytes.of(page.data);
  }

  async write(_key: StoreKey, _bytes: Uint8Array): Promise<void> {
    throw new EmbeddedInvariantError("sequencer: a page written through a read");
  }

  async delete(_key: StoreKey): Promise<void> {
    throw new EmbeddedInvariantError("sequencer: a page deleted through a read");
  }

  protected async find(id: Uint8Array) {
    return await this.db
      .query("treePages")
      .withIndex("by_field_and_id", (q) => q.eq("field", this.field).eq("id", Bytes.buffer(id)))
      .first();
  }
}
