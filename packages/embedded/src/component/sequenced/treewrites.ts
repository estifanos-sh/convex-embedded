import { Hex } from "../../lib/digest";
import { EmbeddedInvariantError } from "../../lib/error";
import type { StoreKey } from "../../sequence/store";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { TreePages } from "./pages";

/**
 * The tree's page store as a batch or a seed writes it: a page written again is live again (it
 * leaves the garbage queue), and a page the tree no longer reaches is deleted in this transaction
 * when no snapshot holds the tree, else queued until the last hold closes. Only the head and held
 * snapshots name pages, so a page the head drops and no hold pins is garbage.
 */
export class TreeWrites extends TreePages {
  /** Page documents this call created, wrote again, and deleted. */
  created = 0;
  reused = 0;
  deleted = 0;

  constructor(
    protected override readonly db: MutationCtx["db"],
    field: string,
    head: ArrayBuffer | undefined,
    top: Uint8Array | undefined,
    private readonly holds: number,
  ) {
    super(db, field, head, top);
  }

  override async write(key: StoreKey, bytes: Uint8Array): Promise<void> {
    if ((await this.find(key.id)) !== null) {
      this.reused++;
      // A page queued while a hold was open stays queued after the last hold closes, until its
      // scheduled collection runs; a page written again is live, whatever the holds now.
      for (const row of await this.db
        .query("garbage")
        .withIndex("by_field_and_id", (q) =>
          q.eq("field", this.field).eq("id", Bytes.buffer(key.id)),
        )
        .collect())
        await this.db.delete(row._id);
      return;
    }
    this.created++;
    await this.db.insert("treePages", {
      field: this.field,
      id: Bytes.buffer(key.id),
      data: Bytes.buffer(bytes),
    });
  }

  override async delete(key: StoreKey): Promise<void> {
    const row = this.loaded.get(Hex.encode(key.id));
    if (row === undefined) throw new EmbeddedInvariantError("sequencer: a dropped page not loaded");
    if (this.holds > 0)
      await this.db.insert("garbage", { field: this.field, id: Bytes.buffer(key.id), page: row });
    else {
      await this.db.delete(row);
      this.deleted++;
    }
  }
}
