import type { Doc, MutationCtx, QueryCtx } from "./server";
import type { Named } from "../../../../docs/spec/fields/sealed.yaml";

export type Vault = { readonly table: string; readonly row: string };

/** {@link Named} */
export class Filings {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Named} */
  async first(user: string, handle: string, count: number): Promise<Doc<"filings">[]> {
    return await this.db
      .query("filings")
      .withIndex("by_user_and_handle_and_at", (q) => q.eq("user", user).eq("handle", handle))
      .take(count);
  }

  /** {@link Named} */
  async held({
    user,
    handle,
    table,
    row,
  }: Vault & Pick<Doc<"filings">, "user" | "handle">): Promise<Doc<"filings"> | null> {
    return await this.db
      .query("filings")
      .withIndex("by_table_and_row_and_user_and_handle", (q) =>
        q.eq("table", table).eq("row", row).eq("user", user).eq("handle", handle),
      )
      .first();
  }

  /** {@link Named} */
  static async file(
    this: void,
    db: MutationCtx["db"],
    {
      user,
      handle,
      table,
      row,
      seated,
    }: Vault & Pick<Doc<"filings">, "user" | "handle" | "seated">,
  ): Promise<void> {
    if ((await new Filings(db).held({ user, handle, table, row })) !== null) return;
    const last = await db
      .query("filings")
      .withIndex("by_user_and_handle_and_at", (q) => q.eq("user", user).eq("handle", handle))
      .order("desc")
      .first();
    await db.insert("filings", {
      user,
      handle,
      table,
      row,
      seated,
      at: last === null ? 0 : last.at + 1,
    });
  }
}
