/**
 * Type-level checks that Embedded's types are Convex's, compiled by `vp check` and never run: the
 * replicated contexts and Convex's are assignable both ways member by member, a replicated
 * function registers and references as Convex's do, `e.*` validators and `replicatedTable` stand
 * where Convex's validators and `defineTable` do, and the client and its options are Convex's.
 */
import {
  defineSchema,
  defineTable,
  type ApiFromModules,
  type DataModelFromSchemaDefinition,
  type FunctionReference,
  type GenericMutationCtx,
  type GenericQueryCtx,
  type RegisteredMutation,
  type RegisteredQuery,
} from "convex/server";
import type { ConvexReactClient, ConvexReactClientOptions } from "convex/react";
import type { ConvexClientOptions } from "convex/browser";
import type { EmbeddedClient } from "../client/client";
import type { ConvexEmbeddedClientOptions } from "../browser/client";
import { v } from "convex/values";

import { e } from "../schema/values";
import { defineEmbeddedSchema, type ReplicatedDataModel } from "../schema/define";
import { replicatedTable } from "../schema/table";
import type { EmbeddedMutationCtx, EmbeddedQueryCtx, Replicated } from "./replicated";

const schema = defineEmbeddedSchema({
  notes: replicatedTable({ body: v.string() }),
  pages: replicatedTable({ title: e.text() }),
});
type Replica = ReplicatedDataModel<typeof schema>;

declare const eq: EmbeddedQueryCtx<Replica>;
declare const em: EmbeddedMutationCtx<Replica>;
declare const gq: GenericQueryCtx<Replica>;
declare const gm: GenericMutationCtx<Replica>;

export const q1: GenericQueryCtx<Replica> = eq;
export const m1: GenericMutationCtx<Replica> = em;
export const q2: EmbeddedQueryCtx<Replica> = gq;
export const m2: EmbeddedMutationCtx<Replica> = gm;
export const qa: GenericQueryCtx<Replica>["auth"] = eq.auth;
export const qs: GenericQueryCtx<Replica>["storage"] = eq.storage;
export const qm: GenericQueryCtx<Replica>["meta"] = eq.meta;
export const qr: GenericQueryCtx<Replica>["runQuery"] = eq.runQuery;
export const ms: GenericMutationCtx<Replica>["scheduler"] = em.scheduler;
export const mr: GenericMutationCtx<Replica>["runMutation"] = em.runMutation;
export const mq: GenericMutationCtx<Replica>["runQuery"] = em.runQuery;
export const mst: GenericMutationCtx<Replica>["storage"] = em.storage;

declare const replicated: Replicated<Replica>;
const rq = replicated.query({ args: { id: v.string() }, handler: async (_c, a) => a.id });
const rm = replicated.mutation({ args: { id: v.string() }, handler: async (_c, a) => a.id });
export const r1: RegisteredQuery<"public", { id: string }, Promise<string>> = rq;
export const r2: RegisteredMutation<"public", { id: string }, Promise<string>> = rm;
declare const mod: { rq: typeof rq; rm: typeof rm };
declare const api: ApiFromModules<{ mod: typeof mod }>;
export const f1: FunctionReference<"query", "public", { id: string }, string> = api.mod.rq;
export const f2: FunctionReference<"mutation", "public", { id: string }, string> = api.mod.rm;
export const ei = replicated.mutation({
  args: { text: e.text(), list: v.array(v.string()) },
  handler: async (_c, a) => a.text,
});
export const ev = v.object({ t: e.text() });
export const t3: DataModelFromSchemaDefinition<typeof schema2> = {} as never;

export const t1 = defineTable({ body: v.string() });
export const t2 = replicatedTable({ body: v.string() });
const schema2 = defineSchema({ notes: t1 });
export type Full = DataModelFromSchemaDefinition<typeof schema>;

declare const embedded: EmbeddedClient;
export const c1: ConvexReactClient = embedded;
declare const reactOptions: ConvexReactClientOptions;
declare const clientOptions: ConvexClientOptions;
export const o1: ConvexEmbeddedClientOptions = reactOptions;
export const o2: ConvexEmbeddedClientOptions = clientOptions;
