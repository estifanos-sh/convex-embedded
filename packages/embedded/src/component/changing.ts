import { Changes } from "./changes";
import type { Doc, MutationCtx } from "./server";
import type { Members } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Members} */
export class Changing {
  constructor(private readonly ctx: MutationCtx) {}

  async next(principal: string): Promise<bigint> {
    return (await new Changes(this.ctx).highest(principal)) + 1n;
  }

  async relist(principal: string, key: string): Promise<void> {
    const gone = await this.#tombstone(principal, key);
    if (gone !== null) await this.ctx.db.delete("directoryGone", gone._id);
  }

  async drop(row: Doc<"directory">): Promise<void> {
    await this.ctx.db.delete("directory", row._id);
    for (const published of await this.ctx.db
      .query("published")
      .withIndex("by_key", (q) => q.eq("key", row.key))
      .collect())
      await this.ctx.db.delete("published", published._id);
    await this.leave(row);
  }

  async leave({ principal, key }: Doc<"directory">): Promise<void> {
    const changed = await this.next(principal);
    const gone = await this.#tombstone(principal, key);
    if (gone === null) await this.ctx.db.insert("directoryGone", { key, principal, changed });
    else await this.ctx.db.patch("directoryGone", gone._id, { changed });
  }

  #tombstone(principal: string, key: string) {
    return this.ctx.db
      .query("directoryGone")
      .withIndex("by_principal_and_key", (q) => q.eq("principal", principal).eq("key", key))
      .unique();
  }
}
