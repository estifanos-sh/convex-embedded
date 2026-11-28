/**
 * A writer's own unfolded rows of a field over `S` ({@link Applied}): the state its last call's
 * log kept, when the control is the one it was kept on and the writer's newest own row is the one
 * it covers; otherwise each row applied again, the first past the cursor's `through`.
 */
import { ConvexError } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc } from "../server";
import type { Field } from "./field";
import { Records } from "./records";
import type { Reads } from "./store";
import { type Version, sameVersion } from "./version";
import type { Applied } from "../../../../../docs/spec/fields/log.yaml";

export class Own {
  constructor(private readonly reads: Reads) {}

  /** The kept state `S` takes in place of the writer's rows on a control at `version` seeded
   * `seed`, or none. */
  async kept(
    field: string,
    writer: string,
    control: { readonly version: Version; readonly seed: string },
  ): Promise<Doc<"chunkApplied"> | undefined> {
    const kept = await this.reads.applied(field, writer);
    if (kept === null || kept.seed !== control.seed || !sameVersion(kept.version, control.version))
      return undefined;
    return (await this.reads.newest(field, writer))?._id === kept.row ? kept : undefined;
  }

  /** The writer's rows applied to `field`'s `S` under its index `own`, or, given the state `kept`
   * the check trusted, `S` standing as that left it: rolled back whole when `S` adopted an outside
   * write or stands on another seed than the one it was kept on, which a check reading every row
   * then reads. */
  async apply(
    field: Field,
    writer: string,
    own: number,
    kept: Doc<"chunkApplied"> | undefined,
  ): Promise<void> {
    if (kept !== undefined) {
      if (field.adopting || kept.seed !== field.control.seed)
        throw new ConvexError({ embeddedUnread: true });
      if (!(await field.stand(kept)))
        throw new EmbeddedInvariantError("chunked: a kept document unread");
      return;
    }
    for (const row of await this.reads.own(field.field, writer)) {
      const through = field.control.cursor.through;
      const first = row.ts === field.control.cursor.ts && row.seq === field.control.cursor.seq + 1;
      for (const record of Records.decode(row.records, row.writer).records) {
        if (first && through !== undefined && record.counter <= through) continue;
        const ops = [...record.ops, ...(record.correction ?? [])];
        await field.need(ops, own);
        await field.apply(ops, own, await field.judge(ops, own));
      }
    }
  }
}
