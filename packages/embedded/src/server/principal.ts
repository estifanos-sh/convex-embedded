import type { GenericDataModel, GenericQueryCtx, UserIdentity } from "convex/server";

import { Partition } from "../lib/partition";
import type { AudienceHandle } from "../component/senders";
import { GET_SESSION, Session } from "./session";
import type { Capability } from "../../../../docs/spec/fields/disclosure.yaml";
import type { Principal as Rule } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Resealed } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Rule}, {@link Capability} */
export class Principal {
  constructor(
    readonly identity: UserIdentity,
    readonly user: string | undefined,
  ) {}

  static async open(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
    users?: ReadonlyMap<string, string | undefined>,
  ): Promise<Principal | undefined> {
    const identity = await ctx.auth.getUserIdentity();
    if (identity === null) return undefined;
    const session = Session.decode(identity);
    if (session === undefined) return new Principal(identity, undefined);
    const user =
      users?.has(session) === true
        ? users.get(session)
        : Principal.user(await ctx.runQuery(GET_SESSION, { sessionId: session }));
    return user === undefined ? undefined : new Principal(identity, user);
  }

  /** {@link Resealed} */
  static async signs(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
    senders: AudienceHandle[],
  ): Promise<{ senders: AudienceHandle[]; principal?: string }> {
    const opened = await Principal.open(ctx);
    return opened === undefined ? { senders } : { senders, principal: opened.name };
  }

  /** {@link Rule} */
  static user(this: void, answer: unknown): string | undefined {
    const user: unknown =
      typeof answer === "object" && answer !== null ? Reflect.get(answer, "userId") : undefined;
    return typeof user === "string" ? user : undefined;
  }

  /** {@link Rule} */
  get name(): string {
    return this.user ?? this.identity.tokenIdentifier;
  }

  get key(): string {
    return Partition.encode(this.name);
  }
}
