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
      ctx.runMutation(this.component.keyrings.append, {
        ...call,
        principal: await Keyrings.#principal(ctx),
      }),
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
      ctx.runQuery(this.component.keyrings.entries, {
        ...read,
        principal: await Keyrings.#principal(ctx),
      }),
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
      ctx.runQuery(this.component.keyrings.wrap, {
        ...read,
        principal: await Keyrings.#principal(ctx),
      }),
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
      ctx.runQuery(this.component.keyrings.recipients, {
        ...read,
        principal: await Keyrings.#principal(ctx),
      }),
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
      ctx.runQuery(this.component.keyrings.senders, {
        ...read,
        principal: await Keyrings.#principal(ctx),
      }),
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
      ctx.runQuery(this.component.keyrings.find, {
        ...read,
        principal: await Keyrings.#principal(ctx),
      }),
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
      ctx.runMutation(this.component.keyrings.join, {
        ...join,
        principal: await Keyrings.#principal(ctx),
      }),
  });

  /** {@link Requested} */
  readonly published = queryGeneric({
    get args() {
      return { name: v.string() };
    },
    get returns() {
      return v.union(v.object({ public: v.bytes() }), v.null());
    },
    handler: async (ctx, read) => {
      const principal = await Principal.open(ctx);
      if (principal === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a keyring is read and written signed in");
      return ctx.runQuery(this.component.directory.published, {
        ...read,
        principal: principal.key,
      });
    },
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
      ctx.runQuery(this.component.keyrings.escrow, {
        ...read,
        principal: await Keyrings.#principal(ctx),
      }),
  });

  /** {@link Module} */
  static async #principal(
    this: void,
    ctx: Pick<GenericQueryCtx<GenericDataModel>, "auth" | "runQuery">,
  ): Promise<string> {
    const principal = await Principal.open(ctx);
    if (principal === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "a keyring is read and written signed in");
    return principal.name;
  }
}
