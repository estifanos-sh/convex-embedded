import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import { hostedError } from "../lib/error";
import type { CrossAsk, CrossReply, ForwardAsk, Kept } from "./batch";
import type { EmbeddedComponent } from "./define";

/** docs/spec/storage/outbox.md, Twice */
export class Forwards {
  constructor(private readonly component: EmbeddedComponent) {}

  /** docs/spec/storage/outbox.md, Twice, Late; docs/spec/sync/reset.md, Pushed */
  async file(
    ctx: Pick<GenericMutationCtx<GenericDataModel>, "runMutation">,
    forwarded: ForwardAsk,
  ): Promise<Kept | null> {
    const crossing: CrossAsk = { request: { forwarded } };
    const receipt: CrossReply = await ctx.runMutation(this.component.fields.push, crossing);
    if (!("kept" in receipt))
      throw hostedError("EMBEDDED_INVARIANT", "a forwarded call's receipt answered a batch's");
    const { kept } = receipt;
    if (kept === "reclaimed") return { reclaimed: true };
    return kept === "moved" ? { moved: true } : kept;
  }
}
