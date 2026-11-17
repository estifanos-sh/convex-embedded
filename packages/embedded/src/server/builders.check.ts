/**
 * Type-level checks of the replicated builders, compiled by `vp check` and never run: each is
 * Assignable to Convex's builder for its kind and visibility, so convex-helpers' `customQuery`
 * and `customMutation` wrap it (typed as Convex's builder, which is how they infer the data model), and a bare handler registers as in Convex.
 */
import { customMutation, customQuery } from "convex-helpers/server/customFunctions";
import type { MutationBuilder, QueryBuilder } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, type ReplicatedDataModel } from "../schema/define";
import { replicatedTable } from "../schema/table";
import type { Replicated } from "./replicated";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ body: v.string() }),
});
type Replica = ReplicatedDataModel<typeof schema>;
declare const replicated: Replicated<Replica>;

export const queryBuilder: QueryBuilder<Replica, "public"> = replicated.query;
export const internalQueryBuilder: QueryBuilder<Replica, "internal"> = replicated.internalQuery;
export const mutationBuilder: MutationBuilder<Replica, "public"> = replicated.mutation;
export const internalMutationBuilder: MutationBuilder<Replica, "internal"> =
  replicated.internalMutation;

export const wrappedQuery = customQuery(queryBuilder, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});
export const wrappedInternalQuery = customQuery(internalQueryBuilder, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});
export const wrappedMutation = customMutation(mutationBuilder, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});
export const wrappedInternalMutation = customMutation(internalMutationBuilder, {
  args: {},
  input: async () => ({ ctx: {}, args: {} }),
});

export const bareQuery = replicated.query(async (ctx) => ctx.db.query("notes").collect());
export const bareArgs = replicated.internalQuery(async (_ctx, args: { id: string }) => args.id);
export const bareMutation = replicated.mutation(async (ctx, args: { body: string }) =>
  ctx.db.insert("notes", { body: args.body }),
);
export const bareInternalMutation = replicated.internalMutation(async () => null);
