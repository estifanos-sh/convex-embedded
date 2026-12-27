import type { GenericDataModel, GenericMutationCtx } from "convex/server";

import { hostedError } from "../lib/error";
import type { ForwardAsk, Kept } from "./batch";
import type { EmbeddedComponent } from "./define";

/** docs/spec/storage/outbox.md, Twice */
export class Forwards {
  constructor(private readonly component: EmbeddedComponent) {}

  /** docs/spec/storage/outbox.md, Twice, Late; a refusal of a call no run files */
  async file(
    ctx: Pick<GenericMutationCtx<GenericDataModel>, "runMutation">,
    { epoch, ...forwarded }: ForwardAsk,
  ): Promise<Kept | null> {
    const answered = await ctx.runMutation(this.component.writes.cross, {
      by: "forward",
      audiences: [],
      held: [],
      forwarded: { ...forwarded, ...(typeof epoch === "string" ? { epoch } : {}) },
    });
    if (answered.kind === "kept") return answered.kept;
    if (answered.kind !== "crossed")
      throw hostedError("EMBEDDED_INVARIANT", "a refusal's receipt answered a write's");
    return null;
  }
}
