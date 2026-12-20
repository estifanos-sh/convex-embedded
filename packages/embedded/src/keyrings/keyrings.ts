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
  entriesValidator,
  headValidator,
  joinValidator,
  joinedValidator,
  recipientValidator,
  recipientsValidator,
} from "../component/keyring";
import { hostedError } from "../lib/error";
import { Principal } from "../server/principal";
import type { Appended, Invited, Retained, Module } from "../../../../docs/spec/sync/keys.yaml";
import type { Requested } from "../../../../docs/spec/sync/seal.yaml";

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

  /** {@link Appended} */
  readonly entries = queryGeneric({
    get args() {
      return {
        root: v.string(),
        from: v.number(),
        count: v.number(),
        via: v.optional(v.string()),
        token: v.optional(v.string()),
      };
    },
    get returns() {
      return entriesValidator();
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.keyrings.entries, await Keyrings.#signed(ctx, read)),
  });

  /** {@link Retained} */
  readonly wrap = queryGeneric({
    get args() {
      return { root: v.string(), member: v.string() };
    },
    get returns() {
      return v.union(
        v.object({
          key: v.string(),
          recipient: recipientValidator().fields.recipient,
          bytes: v.bytes(),
        }),
        v.null(),
      );
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.keyrings.wrap, await Keyrings.#signed(ctx, read)),
  });

  /** {@link Retained} */
  readonly recipients = queryGeneric({
    get args() {
      return {
        root: v.string(),
        key: v.string(),
        after: v.string(),
        count: v.number(),
        token: v.optional(v.string()),
      };
    },
    get returns() {
      return recipientsValidator();
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.keyrings.recipients, await Keyrings.#signed(ctx, read)),
  });

  /** {@link Appended} */
  readonly senders = queryGeneric({
    get args() {
      return { root: v.string(), key: v.string(), after: v.string(), count: v.number() };
    },
    get returns() {
      return v.array(v.object({ sender: v.string(), bytes: v.bytes() }));
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.keyrings.senders, await Keyrings.#signed(ctx, read)),
  });

  /** {@link Appended} */
  readonly find = queryGeneric({
    get args() {
      return {
        name: v.optional(v.object({ table: v.string(), row: v.string() })),
        user: v.optional(v.string()),
      };
    },
    get returns() {
      return v.array(v.string());
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.keyrings.find, await Keyrings.#signed(ctx, read)),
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

  /** {@link Requested} */
  readonly published = queryGeneric({
    get args() {
      return { name: v.string() };
    },
    get returns() {
      return v.union(v.object({ public: v.bytes() }), v.null());
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.directory.published, {
        ...read,
        principal: (await Keyrings.#opened(ctx)).key,
      }),
  });

  /** {@link Invited} */
  readonly escrow = queryGeneric({
    get args() {
      return { token: v.string() };
    },
    get returns() {
      return v.union(joinedValidator(), v.null());
    },
    handler: async (ctx, read) =>
      ctx.runQuery(this.component.keyrings.escrow, await Keyrings.#signed(ctx, read)),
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
