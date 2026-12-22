import type { GenericDataModel, GenericQueryCtx, UserIdentity } from "convex/server";

import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import { Partition } from "../lib/partition";
import { GET_SESSION, Session } from "./session";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Principal as Rule } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/** {@link Rule}, {@link Capability} */
export class Principal {
  constructor(
    readonly identity: UserIdentity,
    readonly user: string | undefined,
  ) {}

  static async open(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
    sessions?: ReadonlyMap<string, Promise<unknown>>,
  ): Promise<Principal | undefined> {
    const identity = await ctx.auth.getUserIdentity();
    if (identity === null) return undefined;
    const session = Session.decode(identity);
    if (session === undefined) return new Principal(identity, undefined);
    const answer: unknown = await (sessions?.get(session) ??
      ctx.runQuery(GET_SESSION, { sessionId: session }));
    const user: unknown =
      typeof answer === "object" && answer !== null ? Reflect.get(answer, "userId") : undefined;
    return typeof user === "string" ? new Principal(identity, user) : undefined;
  }

  /** {@link Unreturned} */
  static token(this: void, identity: UserIdentity | null): string {
    return identity === null
      ? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY
      : Partition.encode(identity.tokenIdentifier);
  }

  /** {@link Rule} */
  get name(): string {
    return this.user ?? this.identity.tokenIdentifier;
  }

  get key(): string {
    return Partition.encode(this.name);
  }
}
