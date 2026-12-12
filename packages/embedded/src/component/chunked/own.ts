/** {@link Applied} */
import { ConvexError } from "convex/values";

import type { Kept } from "./applied";
import type { Field } from "./field";
import { Records } from "./records";
import type { Reads } from "./store";
import { type Pair, type Version, sameVersion, unseeded } from "./version";
import type { Applied, Reseeded } from "../../../../../docs/spec/fields/log.yaml";

export class Own {
  constructor(private readonly reads: Reads) {}

  /** {@link Applied} */
  async kept(
    field: string,
    writer: string,
    control: { readonly version: Version; readonly seed: string },
  ): Promise<Kept | undefined> {
    const kept = (await this.reads.newest(field, writer))?.kept;
    return kept === undefined ||
      kept.seed !== control.seed ||
      !sameVersion(kept.version, control.version)
      ? undefined
      : kept;
  }

  /** {@link Applied} {@link Reseeded} */
  async apply(field: Field, writer: string, own: number, kept: Kept | undefined): Promise<void> {
    if (kept !== undefined) {
      if (field.first !== undefined || kept.seed !== field.control.seed)
        throw new ConvexError({ embeddedUnread: true });
      await field.stand(kept);
      return;
    }
    for (const row of await this.reads.own(field.field, writer)) {
      if (Own.replaced(field, row) || (row.seed !== undefined && row.seed !== field.control.seed))
        continue;
      const through = field.control.cursor.through;
      const first = row.ts === field.control.cursor.ts && row.seq === field.control.cursor.seq + 1;
      for (const record of Records.decode(row.records, row.writer).records) {
        if (first && through !== undefined && record.counter <= through) continue;
        const ops = Records.folded(record);
        await field.need(ops, own);
        await field.apply(ops, own, await field.judge(ops, own));
      }
    }
  }

  /** {@link Reseeded} */
  static replaced(this: void, field: Field, row: { readonly pair?: Pair }): boolean {
    return unseeded(row.pair?.control, field.control.seeded);
  }
}
