import type { MutationCtx, QueryCtx } from "./server";
import type { Stateless } from "../../../../docs/spec/sync/pages.yaml";

/** The row-sync era every page is read at ({@link Stateless}). */
export class Eras<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** 0 until `rotate` first runs. */
  async read(): Promise<number> {
    return (await this.ctx.db.query("eras").first())?.era ?? 0;
  }

  /**
   * Moves row sync to a fresh era. The era is drawn rather than counted: a restore brings back an
   * older counter, which would issue again an era that some replica already holds pages at.
   */
  async rotate(this: Eras<MutationCtx>): Promise<number> {
    const current = await this.ctx.db.query("eras").first();
    const from = current?.era ?? 0;
    let to = from;
    while (to === from) to = Math.floor(Math.random() * 2 ** 52);
    if (current === null) await this.ctx.db.insert("eras", { era: to });
    else await this.ctx.db.patch("eras", current._id, { era: to });
    return to;
  }
}
