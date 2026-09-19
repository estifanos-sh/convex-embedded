import type {
  GenericDataModel,
  GenericMutationCtx,
  GenericQueryCtx,
  SystemDataModel,
} from "convex/server";

import type { DatabaseReader } from "../../src/runtime/database";
import type { StorageActionService } from "../../src/runtime/file";
import type { SchedulerService } from "../../src/runtime/scheduler";

/**
 * Hosted function contexts a test hands to server code that reads only the members it fakes; the
 * one cast per builder is the boundary between the partial fake and Convex's full context type.
 */
export const queryCtx = (
  partial: Partial<GenericQueryCtx<GenericDataModel>> & Record<string, unknown>,
): GenericQueryCtx<GenericDataModel> => partial as unknown as GenericQueryCtx<GenericDataModel>;

export const mutationCtx = (
  partial: Partial<GenericMutationCtx<GenericDataModel>> & Record<string, unknown>,
): GenericMutationCtx<GenericDataModel> =>
  partial as unknown as GenericMutationCtx<GenericDataModel>;

/**
 * The services the embedded contexts declare only as `Record<string, unknown>` and the system
 * reader they type over the application's tables. Tests reach the real types here until the
 * context types name them.
 */
export const scheduler = (ctx: { scheduler: unknown }): SchedulerService =>
  ctx.scheduler as SchedulerService;

export const files = (ctx: { storage: unknown }): StorageActionService =>
  ctx.storage as StorageActionService;

export const system = (db: { system: unknown }): DatabaseReader<SystemDataModel> =>
  db.system as DatabaseReader<SystemDataModel>;
