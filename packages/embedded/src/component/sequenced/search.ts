import type { FunctionHandle } from "convex/server";
import { type Infer, v } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { MutationCtx } from "../server";

/**
 * A searched text's plain copy in its app row: the handle of the app's generated internal
 * mutation that writes it (`embeddedSearch:write`, `bundler/search.ts`), and the row and field it
 * writes.
 */
export const searchValidator = v.object({
  handle: v.string(),
  table: v.string(),
  id: v.string(),
  field: v.string(),
});
export type Searched = Infer<typeof searchValidator>;

/**
 * The copy of a collaborative text a search index names (docs/laws/search.md). A component writes
 * no app table, so the batch that moves the text hands the text it sequenced to the app's
 * mutation through the handle its head holds; `runMutation` runs it in the batch's transaction,
 * so Convex's own index reads the sequenced text the moment the batch commits, and never a text
 * no batch placed.
 */
export class Search {
  constructor(private readonly ctx: MutationCtx) {}

  async write({ handle, table, id, field }: Searched, text: string): Promise<void> {
    if (!Search.#mutation(handle))
      throw new EmbeddedInvariantError(`sequencer: ${handle} names no function`);
    await this.ctx.runMutation(handle, { table, id, field, text });
  }

  static #mutation(this: void, handle: string): handle is FunctionHandle<"mutation"> {
    return handle.startsWith("function://");
  }
}
