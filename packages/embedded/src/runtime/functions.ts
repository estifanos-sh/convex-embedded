import type {
  ActionMeta,
  GenericDatabaseReader,
  GenericDatabaseWriter,
  AdvancedRunQueryOptions,
  GenericDataModel,
  MutationMeta,
  QueryMeta,
  StorageActionWriter,
  TransactionLimits,
  UserIdentity,
} from "convex/server";
import type { GenericId } from "convex/values";

export type FunctionPlacement = "replicated" | "remote" | "local";

export interface QueryCtx<DM extends GenericDataModel> {
  auth: { getUserIdentity(): Promise<UserIdentity | null> };
  db: GenericDatabaseReader<DM>;
  meta: QueryMeta;
  runQuery: (
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: { transactionLimits?: TransactionLimits },
  ) => Promise<unknown>;
  storage: Record<string, unknown>;
}

export interface MutationCtx<DM extends GenericDataModel> {
  auth: { getUserIdentity(): Promise<UserIdentity | null> };
  db: GenericDatabaseWriter<DM>;
  meta: MutationMeta;
  runQuery: (
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: AdvancedRunQueryOptions,
  ) => Promise<unknown>;
  runMutation: (
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: { transactionLimits?: TransactionLimits },
  ) => Promise<unknown>;
  scheduler: Record<string, unknown>;
  storage: Record<string, unknown>;
}

/** `ctx.scheduler` in an action or a local mutation: Convex's, over the runtime's references. */
export interface ActionScheduler {
  runAfter(
    delayMs: number,
    ref: FunctionReference,
    args?: Record<string, unknown>,
  ): Promise<GenericId<"_scheduled_functions">>;
  runAt(
    timestamp: number | Date,
    ref: FunctionReference,
    args?: Record<string, unknown>,
  ): Promise<GenericId<"_scheduled_functions">>;
  cancel(id: GenericId<"_scheduled_functions">): Promise<void>;
}

export interface ActionCtx<_DM extends GenericDataModel> {
  auth: { getUserIdentity(): Promise<UserIdentity | null> };
  meta: ActionMeta;
  runAction: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  runMutation: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  runQuery: (ref: FunctionReference, args?: Record<string, unknown>) => Promise<unknown>;
  scheduler: ActionScheduler;
  storage: StorageActionWriter;
}

export type FunctionReference =
  | string
  | { kind: "query" | "mutation" | "action"; placement: "local" }
  | import("convex/server").FunctionReference<"query" | "mutation" | "action", any, any, any, any>
  | import("convex/server").FunctionReference_future<
      "query" | "mutation" | "action",
      any,
      any,
      any,
      any
    >;

export type FunctionVisibility = "public" | "internal";
