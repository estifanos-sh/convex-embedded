/**
 * Type-level checks of the replicated builders, compiled by `vp check` and never run: each is
 * assignable to Convex's builder for its kind and visibility, convex-helpers' `customQuery` and
 * `customMutation` wrap it directly and infer the replicated data model, a handler of the wrapped
 * builder or of the builder itself cannot reach a hosted-only table, a bare handler registers as
 * in Convex, an args validator's type reaches the handler of the object form, and a sealed field
 * is `Sealed<T>` to the handler and `T` to the caller and reader.
 */
import { customMutation, customQuery } from "convex-helpers/server/customFunctions";
import {
  defineTable,
  type DataModelFromSchemaDefinition,
  type RegisteredMutation,
  type RegisteredQuery,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type MutationBuilder,
  type QueryBuilder,
} from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, type ReplicatedDataModel } from "../schema/define";
import { replicatedTable } from "../schema/table";
import { e, type Sealed } from "../schema/values";
import type { Replicated } from "./replicated";

const title = e.sealed(v.string(), "team");
const schema = defineEmbeddedSchema({
  notes: replicatedTable({ body: v.string() }),
  secrets: defineTable({ value: v.string() }),
  teams: replicatedTable({ name: v.string() }),
  members: replicatedTable({ team: v.id("teams"), user: e.readers("team") }),
  sealed: replicatedTable({ team: v.id("teams"), title }),
});
type Replica = ReplicatedDataModel<typeof schema>;
type Full = DataModelFromSchemaDefinition<typeof schema>;
declare const replicated: Replicated<Replica>;

export const queryBuilder: QueryBuilder<Replica, "public"> = replicated.query;
export const internalQueryBuilder: QueryBuilder<Replica, "internal"> = replicated.internalQuery;
export const mutationBuilder: MutationBuilder<Replica, "public"> = replicated.mutation;
export const internalMutationBuilder: MutationBuilder<Replica, "internal"> =
  replicated.internalMutation;

export const wrappedQuery = customQuery(replicated.query, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});
export const wrappedInternalQuery = customQuery(replicated.internalQuery, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});
export const wrappedMutation = customMutation(replicated.mutation, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});
export const wrappedInternalMutation = customMutation(replicated.internalMutation, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});

export const customRead = wrappedQuery({
  args: { body: v.string() },
  handler: async (ctx, args) => {
    const notes = await ctx.db.query("notes").collect();
    return notes.filter((note) => note.body === args.body);
  },
});
export const customInternalRead = wrappedInternalQuery({
  args: {},
  handler: async (ctx) => ctx.db.query("notes").collect(),
});
export const customWrite = wrappedMutation({
  args: { body: v.string() },
  handler: async (ctx, args) => ctx.db.insert("notes", { body: args.body }),
});
export const customInternalWrite = wrappedInternalMutation({
  args: {},
  handler: async (ctx) => ctx.db.insert("notes", { body: "" }),
});
export const customHostedRead = wrappedQuery({
  args: {},
  // @ts-expect-error a wrapped replicated query cannot reach a hosted-only table
  handler: async (ctx) => ctx.db.query("secrets").collect(),
});
export const customHostedWrite = wrappedMutation({
  args: {},
  // @ts-expect-error a wrapped replicated mutation cannot reach a hosted-only table
  handler: async (ctx) => ctx.db.insert("secrets", { value: "" }),
});

export const hostedRead = replicated.query({
  args: {},
  // @ts-expect-error a replicated query cannot reach a hosted-only table
  handler: async (ctx) => ctx.db.query("secrets").collect(),
});
// @ts-expect-error a handler typed on a hosted context of the wider model is refused
export const hostedQueryCtx = replicated.query(async (ctx: GenericQueryCtx<Full>) =>
  ctx.db.query("secrets").collect(),
);
// @ts-expect-error a handler typed on a hosted context of the wider model is refused
export const hostedMutationCtx = replicated.mutation(async (ctx: GenericMutationCtx<Full>) =>
  ctx.db.insert("secrets", { value: "" }),
);

export const bareQuery = replicated.query(async (ctx) => ctx.db.query("notes").collect());
export const bareArgs = replicated.internalQuery(async (_ctx, args: { id: string }) => args.id);
export const bareMutation = replicated.mutation(async (ctx, args: { body: string }) =>
  ctx.db.insert("notes", { body: args.body }),
);
export const bareInternalMutation = replicated.internalMutation(async () => null);

export const contextualQuery = replicated.query({
  args: { id: v.id("notes"), limit: v.number() },
  handler: async (ctx, args) => {
    const note = await ctx.db.get(args.id);
    // @ts-expect-error the args validator types `limit` as a number
    const prefix: string = args.limit;
    return note === null ? prefix : note.body.slice(0, args.limit);
  },
});
export const contextualMutation = replicated.internalMutation({
  args: { body: v.string() },
  returns: v.id("notes"),
  handler: async (ctx, args) => {
    // @ts-expect-error the args validator declares no `title`
    args.title satisfies unknown;
    return ctx.db.insert("notes", { body: args.body });
  },
});
export const contextualReturns = replicated.query({
  args: {},
  returns: v.string(),
  // @ts-expect-error the returns validator types the handler's value as a string
  handler: async () => 1,
});

export const sealedWrite = replicated.mutation({
  args: { team: v.id("teams"), title },
  handler: async (ctx, args) => {
    // @ts-expect-error a handler cannot read a sealed value's plaintext
    void args.title.trim();
    const kept: Sealed<string> = args.title;
    return ctx.db.insert("sealed", { team: args.team, title: kept });
  },
});
export const sealedRead = replicated.query({
  args: {},
  handler: async (ctx) => ctx.db.query("sealed").collect(),
});
type Called<F> = F extends RegisteredMutation<"public", infer Args, unknown> ? Args : never;
type Answered<F> = F extends RegisteredQuery<"public", never, infer Value> ? Awaited<Value> : never;
export const sealedCall: Called<typeof sealedWrite>["title"] = "plaintext at the call";
export const sealedAnswer: Answered<typeof sealedRead>[number]["title"] = "plaintext answered";
export const wrappedSealed = wrappedMutation({
  args: { team: v.id("teams"), title },
  handler: async (ctx, args) => ctx.db.insert("sealed", { team: args.team, title: args.title }),
});
