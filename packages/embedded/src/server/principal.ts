import type { GenericDataModel, GenericQueryCtx, UserIdentity } from "convex/server";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { GET_SESSION, Session } from "./session";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Principal as Rule } from "../../../../docs/spec/sync/auth/partitions.yaml";

/**
 * The caller as the deployment partitions it ({@link Rule}): its identity, and the user its
 * Convex Auth session belongs to when its token names one. Its key is the one every capability a
 * page or feed mints is sealed to ({@link Capability}), and every upload is reserved under.
 */
export class Principal {
  constructor(
    readonly identity: UserIdentity,
    readonly user: string | undefined,
  ) {}

  /**
   * The caller's principal: none signed out, nor for a session Convex Auth's `getSession` answers
   * gone, whose identity names no user. One component query when the token names a session.
   */
  static async open(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
  ): Promise<Principal | undefined> {
    const identity = await ctx.auth.getUserIdentity();
    if (identity === null) return undefined;
    const session = Session.decode(identity);
    if (session === undefined) return new Principal(identity, undefined);
    const answer: unknown = await ctx.runQuery(GET_SESSION, {
      sessionId: session,
    });
    const user: unknown =
      typeof answer === "object" && answer !== null ? Reflect.get(answer, "userId") : undefined;
    return typeof user === "string" ? new Principal(identity, user) : undefined;
  }

  /** The key of the partition the principal's data lives in. */
  get key(): string {
    const principal = this.user ?? this.identity.tokenIdentifier;
    const bytes = new TextEncoder().encode(principal);
    if (new TextDecoder().decode(bytes) !== principal)
      throw new EmbeddedInvalidArgumentError("a principal is not well-formed text");
    return `ik_${Hex.encode(new Hasher(Domain.AUTHENTICATED_IDENTITY).bytes(bytes).finish())}`;
  }
}
