import type { GenericDataModel, GenericQueryCtx } from "convex/server";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";

/**
 * The caller's identity as the deployment names it: a key derived from its token's identifier, the
 * one every capability a page or feed mints is sealed to ({@link Capability}), and every
 * upload is reserved under.
 */
export class Identities {
  static async of(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth">,
  ): Promise<string | undefined> {
    const identity = await ctx.auth.getUserIdentity();
    return identity === null ? undefined : Identities.key(identity.tokenIdentifier);
  }

  /** The key of the partition an authenticated identity's data lives in, from its token identifier. */
  static key(this: void, tokenIdentifier: string): string {
    const bytes = new TextEncoder().encode(tokenIdentifier);
    if (new TextDecoder().decode(bytes) !== tokenIdentifier)
      throw new EmbeddedInvalidArgumentError("a token identifier is not well-formed text");
    return `ik_${Hex.encode(new Hasher(Domain.AUTHENTICATED_IDENTITY).bytes(bytes).finish())}`;
  }
}
