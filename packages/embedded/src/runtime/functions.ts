import type { GenericDataModel } from "convex/server";
import type { UserIdentity } from "convex/server";
import type { GenericValidator, PropertyValidators } from "convex/values";
import type { DatabaseReader, DatabaseWriter } from "./database";

export type FunctionPlacement = "replicated" | "remote" | "local";

export interface QueryCtx<DM extends GenericDataModel> {
  auth: { getUserIdentity(): Promise<UserIdentity | null> };
  db: DatabaseReader<DM>;
  meta: Record<string, never>;
  runQuery: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  storage: Record<string, unknown>;
}

export interface MutationCtx<DM extends GenericDataModel> {
  auth: { getUserIdentity(): Promise<UserIdentity | null> };
  db: DatabaseWriter<DM>;
  meta: Record<string, never>;
  runQuery: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  runMutation: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  runSnapshotQuery: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  scheduler: Record<string, unknown>;
  storage: Record<string, unknown>;
}

export interface ActionCtx<_DM extends GenericDataModel> {
  auth: { getUserIdentity(): Promise<UserIdentity | null> };
  meta: Record<string, never>;
  runAction: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  runMutation: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  runQuery: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  scheduler: Record<string, unknown>;
  storage: Record<string, unknown>;
}

export type FunctionReference =
  | string
  | { kind: "query" | "mutation" | "action"; placement: "local" }
  | import("convex/server").FunctionReference<"query" | "mutation" | "action", any, any, any, any>;

export type FunctionVisibility = "public" | "internal";

interface RegisteredBase {
  placement: FunctionPlacement;
  args?: PropertyValidators;
  returns?: GenericValidator;
  visibility?: FunctionVisibility;
  /** The merge fields the function reads, per table; omitted means every declared field. */
  merge?: Readonly<Record<string, readonly string[]>>;
}

export interface RegisteredQuery extends RegisteredBase {
  kind: "query";
  handler: (ctx: QueryCtx<GenericDataModel>, args: Record<string, unknown>) => unknown;
}

export interface RegisteredMutation extends RegisteredBase {
  kind: "mutation";
  handler: (ctx: MutationCtx<GenericDataModel>, args: Record<string, unknown>) => unknown;
}

export interface RegisteredAction extends RegisteredBase {
  kind: "action";
  placement: "remote" | "local";
  handler: (ctx: ActionCtx<GenericDataModel>, args: Record<string, unknown>) => unknown;
}

export type RegisteredFunction = RegisteredQuery | RegisteredMutation | RegisteredAction;
