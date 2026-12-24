import type { FunctionArgs, GenericDataModel, GenericMutationCtx } from "convex/server";

import { hostedError } from "../lib/error";
import type { ForwardOutcome } from "./batch";
import type { EmbeddedComponent } from "./define";

type Forwarded = Extract<
  FunctionArgs<EmbeddedComponent["fields"]["push"]>["request"],
  { forwarded: unknown }
>["forwarded"];

/** docs/spec/storage/outbox.md, Twice */
export class Forwards {
  constructor(private readonly component: EmbeddedComponent) {}

  /** docs/spec/storage/outbox.md, Twice, Late */
  async file(
    ctx: Pick<GenericMutationCtx<GenericDataModel>, "runMutation">,
    forwarded: Forwarded,
  ): Promise<ForwardOutcome | "reclaimed" | null> {
    const receipt = await ctx.runMutation(this.component.fields.push, { request: { forwarded } });
    if (!("kept" in receipt))
      throw hostedError("EMBEDDED_INVARIANT", "a forwarded call's receipt answered a batch's");
    return receipt.kept;
  }
}
