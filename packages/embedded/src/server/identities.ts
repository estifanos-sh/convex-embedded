import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import { identityKey } from "../merge/identity";

/**
 * The caller's identity as the deployment names it: a key derived from its token's identifier, the
 * one every capability a page or feed mints is sealed to (§2.3), and every upload is reserved under.
 */
export class Identities {
  static async of(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth">,
  ): Promise<string | undefined> {
    const identity = await ctx.auth.getUserIdentity();
    return identity === null ? undefined : identityKey(identity.tokenIdentifier);
  }
}
