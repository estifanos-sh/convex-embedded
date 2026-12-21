import type { GenericDataModel, PaginationOptions, PaginationResult } from "convex/server";

import type { EmbeddedCallRevision } from "../contract/revision";
import type { Installation } from "./installation";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";
import type { Called, Kept } from "../../../../docs/spec/mutations/revisions.yaml";

/** {@link Called} */
export class Calls<DataModel extends GenericDataModel> {
  constructor(private readonly installation: Installation) {}

  /** {@link Called} */
  async list(
    ctx: EmbeddedQueryCtx<DataModel>,
    paginationOpts: PaginationOptions,
  ): Promise<PaginationResult<EmbeddedCallRevision>> {
    return await ctx.runQuery(this.installation.component.rev.calls, { paginationOpts });
  }

  /** {@link Kept} */
  async remove(ctx: EmbeddedMutationCtx<DataModel>, revId: string): Promise<null> {
    return await ctx.runMutation(this.installation.component.rev.remove, {
      revId,
      of: { subject: "call" },
    });
  }
}
