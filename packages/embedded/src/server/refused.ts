import type { GenericDataModel, PaginationOptions, PaginationResult } from "convex/server";

import type { EmbeddedNotice, EmbeddedRevision } from "../contract/revision";
import type { Installation } from "./installation";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx } from "./replicated";
import type { Refused as Listed } from "../../../../docs/spec/mutations/revisions.yaml";

/** {@link Listed} */
export class Refused<DataModel extends GenericDataModel> {
  constructor(private readonly installation: Installation) {}

  /** {@link Listed} */
  async list(
    ctx: EmbeddedQueryCtx<DataModel>,
    paginationOpts: PaginationOptions,
  ): Promise<PaginationResult<EmbeddedNotice>> {
    return await ctx.runQuery(this.installation.component.rev.refused, { paginationOpts });
  }

  /** {@link Listed} */
  async at(
    ctx: EmbeddedQueryCtx<DataModel>,
    place: string,
    paginationOpts: PaginationOptions,
  ): Promise<PaginationResult<EmbeddedRevision>> {
    return await ctx.runQuery(this.installation.component.rev.placed, { place, paginationOpts });
  }

  /** {@link Listed} */
  async get(ctx: EmbeddedQueryCtx<DataModel>, place: string): Promise<EmbeddedNotice | null> {
    return await ctx.runQuery(this.installation.component.rev.notice, { place });
  }

  /** {@link Listed} */
  async remove(ctx: EmbeddedMutationCtx<DataModel>, revId: string): Promise<null> {
    return await ctx.runMutation(this.installation.component.rev.dismiss, { revId });
  }
}
