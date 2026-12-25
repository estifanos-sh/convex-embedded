/** {@link Composed} */
import type { Freed } from "../pass";
import type { MutationCtx } from "../server";
import { Walk } from "../walk";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Reseeded } from "../../../../../docs/spec/fields/log.yaml";

export class Free {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Composed} {@link Reseeded} */
  async step(work: Freed): Promise<Freed | null> {
    const { field, generation, items } = work;
    if ((await this.ctx.db.get("chunkHeads", work.head)) === null) return null;
    const walk = new Walk(this.ctx);
    for (let at = work.done; at < (items?.length ?? 1); at += 1) {
      const address = items?.[at];
      if (at > work.done && (await walk.spent())) return { ...work, done: at };
      for (const table of ["chunkBodies", "chunkMaps"] as const) {
        const stopped = await walk.delete(
          table,
          walk.ranges(table, "by_inc", [
            (q) => {
              const held = q.eq("field", field).eq("generation", generation);
              return address === undefined ? held : held.eq("address", address);
            },
          ]),
          () => true,
        );
        if (stopped === true) return { ...work, done: at };
      }
    }
    return null;
  }
}
