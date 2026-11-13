import { type Infer, v } from "convex/values";

import { DocumentSize } from "../../lib/size";
import type { Pass } from "../pass";
import type { Doc, MutationCtx } from "../server";
import type { Collected } from "../../../../../docs/spec/fields/log.yaml";

const STEP_DOCUMENTS = 2048;
const STEP_BYTES = 2_097_152;

export const droppedValidator = v.object({
  table: v.string(),
  rowId: v.string(),
  fields: v.array(v.string()),
});

export type Dropped = Infer<typeof droppedValidator>;

/** {@link Collected} */
export class Collect {
  constructor(private readonly db: MutationCtx["db"]) {}

  async start(pass: Pass, { table, rowId, fields }: Dropped): Promise<void> {
    if (!(await this.#held({ table, rowId, fields }))) return;
    await pass.start({ pass: "collect", table, rowId, fields: [...fields] });
  }

  async #held({ table, rowId, fields }: Dropped): Promise<boolean> {
    const fence = await this.#fence(table, rowId).first();
    if (fence !== null) return true;
    for (const field of fields)
      if (
        (await this.db
          .query("fieldControl")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) !== null
      )
        return true;
    return false;
  }

  #fence(table: string, rowId: string) {
    return this.db
      .query("fieldFences")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId));
  }

  async step({ table, rowId, fields }: Dropped): Promise<boolean> {
    let documents = 0;
    let bytes = 0;
    const spent = (): boolean => documents >= STEP_DOCUMENTS || bytes >= STEP_BYTES;
    for (const field of fields)
      for await (const doc of this.#documents(field)) {
        await this.db.delete(doc._id);
        documents += 1;
        bytes += DocumentSize.value(doc);
        if (spent()) return true;
      }
    for await (const doc of this.#fence(table, rowId)) {
      await this.db.delete(doc._id);
      documents += 1;
      if (spent()) return true;
    }
    return false;
  }

  async *#documents(
    field: string,
  ): AsyncGenerator<
    Doc<
      | "fieldLive"
      | "fieldLog"
      | "fieldShown"
      | "fieldPages"
      | "fieldNodes"
      | "fieldIds"
      | "fieldMoves"
      | "fieldKeys"
      | "fieldLists"
      | "fieldSeeds"
      | "fieldSeeded"
      | "fieldReached"
      | "fieldRendered"
      | "fieldRoots"
      | "fieldControl"
    >
  > {
    const { db } = this;
    yield* db.query("fieldLive").withIndex("by_field", (q) => q.eq("field", field));
    yield* db.query("fieldRendered").withIndex("by_field", (q) => q.eq("field", field));
    yield* db.query("fieldLog").withIndex("by_cursor", (q) => q.eq("field", field));
    yield* db.query("fieldShown").withIndex("by_writer", (q) => q.eq("field", field));
    yield* db.query("fieldLists").withIndex("by_cursor", (q) => q.eq("field", field));
    yield* db.query("fieldSeeded").withIndex("by_slot", (q) => q.eq("field", field));
    yield* db.query("fieldSeeds").withIndex("by_field", (q) => q.eq("field", field));
    yield* db.query("fieldKeys").withIndex("by_key", (q) => q.eq("field", field));
    yield* db.query("fieldReached").withIndex("by_slot", (q) => q.eq("field", field));
    yield* db.query("fieldIds").withIndex("by_lo", (q) => q.eq("field", field));
    yield* db.query("fieldMoves").withIndex("by_k", (q) => q.eq("field", field));
    yield* db.query("fieldPages").withIndex("by_field", (q) => q.eq("field", field));
    yield* db.query("fieldNodes").withIndex("by_field", (q) => q.eq("field", field));
    yield* db.query("fieldRoots").withIndex("by_field", (q) => q.eq("field", field));
    yield* db.query("fieldControl").withIndex("by_field", (q) => q.eq("field", field));
  }
}
