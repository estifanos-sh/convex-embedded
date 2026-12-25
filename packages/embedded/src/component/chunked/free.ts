/** {@link Composed} */
import type { Freed } from "../pass";
import type { MutationCtx } from "../server";
import { Walk } from "../walk";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

export class Free {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Composed} */
  async step(work: Freed): Promise<Freed | null> {
    const { field, seeded } = work;
    const head = await this.ctx.db.get("chunkHeads", work.head);
    if (head === null || head.seeded?.nonce !== seeded?.nonce) return null;
    const walk = new Walk(this.ctx);
    for (let at = work.done; at < work.items.length; at += 1) {
      const address = work.items[at];
      const stopped =
        (at > work.done && (await walk.spent())) ||
        (await walk.delete(
          "chunkBodies",
          walk.ranges("chunkBodies", "by_inc", [
            (q) => q.eq("field", field).eq("address", address),
          ]),
          () => true,
        )) ||
        (await walk.delete(
          "chunkMaps",
          walk.ranges("chunkMaps", "by_inc", [(q) => q.eq("field", field).eq("address", address)]),
          () => true,
        ));
      if (stopped === true) return { ...work, done: at };
    }
    return null;
  }
}
