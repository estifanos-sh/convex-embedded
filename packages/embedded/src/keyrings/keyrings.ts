import {
  type GenericDataModel,
  type GenericQueryCtx,
  mutationGeneric,
  queryGeneric,
} from "convex/server";
import { v } from "convex/values";

import type { ComponentApi } from "../component/_generated/component";
import {
  appendedValidator,
  headValidator,
  joinValidator,
  joinedValidator,
  keyringAnswerValidator,
  keyringReadValidator,
} from "../component/keyring";
import { hostedError } from "../lib/error";
import { Principal } from "../server/principal";
import type { Appended, Invited, Module } from "../../../../docs/spec/sync/keys.yaml";
import type { Keyrings as KeyringReads } from "../../../../docs/spec/sync/remote.yaml";

type Signer = Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">;

/** {@link Module} */
export class Keyrings {
  constructor(private readonly component: ComponentApi<string | undefined>) {}

  /** {@link Appended} */
  readonly append = mutationGeneric({
    get args() {
      return appendedValidator().fields;
    },
    get returns() {
      return headValidator();
    },
    handler: async (ctx, call) =>
      ctx.runMutation(this.component.keyrings.append, await Keyrings.#signed(ctx, call)),
  });

  /**
   * {@link KeyringReads}: the reads in order, each answered or refused as its own read would be,
   * until the next would not fit the transaction's limits, in one call of the component.
   */
  readonly reads = queryGeneric({
    get args() {
      return { reads: v.array(v.object({ key: v.string(), read: keyringReadValidator() })) };
    },
    get returns() {
      return v.array(keyringAnswerValidator());
    },
    handler: async (ctx, { reads }) => {
      const { name, key } = await Keyrings.#opened(ctx);
      return await ctx.runQuery(this.component.keyrings.reads, { principal: name, key, reads });
    },
  });

  /** {@link Invited} */
  readonly join = mutationGeneric({
    get args() {
      return joinValidator().fields;
    },
    get returns() {
      return joinedValidator();
    },
    handler: async (ctx, join) =>
      ctx.runMutation(this.component.keyrings.join, await Keyrings.#signed(ctx, join)),
  });

  /** {@link Module} */
  static async #opened(this: void, ctx: Signer): Promise<Principal> {
    const principal = await Principal.open(ctx);
    if (principal === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a keyring is read and written signed in");
    return principal;
  }

  /** {@link Module} */
  static async #signed<Call extends object>(
    this: void,
    ctx: Signer,
    call: Call,
  ): Promise<Call & { principal: string }> {
    return { ...call, principal: (await Keyrings.#opened(ctx)).name };
  }
}
