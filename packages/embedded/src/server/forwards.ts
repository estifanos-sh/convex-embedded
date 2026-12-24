import type { FunctionArgs, GenericDataModel, GenericMutationCtx } from "convex/server";

import { hostedError } from "../lib/error";
import type { Kept } from "./batch";
import type { EmbeddedComponent } from "./define";

type Forwarded = Extract<
  FunctionArgs<EmbeddedComponent["fields"]["push"]>["request"],
  { forwarded: unknown }
>["forwarded"];

/** docs/spec/storage/outbox.md, Twice */
export class Forwards {
  constructor(private readonly component: EmbeddedComponent) {}

  /** docs/spec/storage/outbox.md, Twice, Late; docs/spec/sync/reset.md, Pushed */
  async file(
    ctx: Pick<GenericMutationCtx<GenericDataModel>, "runMutation">,
    forwarded: Forwarded,
  ): Promise<Kept | null> {
    const receipt = await ctx.runMutation(this.component.fields.push, { request: { forwarded } });
    if (!("kept" in receipt))
      throw hostedError("EMBEDDED_INVARIANT", "a forwarded call's receipt answered a batch's");
    const { kept } = receipt;
    if (kept === "reclaimed") return { reclaimed: true };
    return kept === "moved" ? { moved: true } : kept;
  }
}
