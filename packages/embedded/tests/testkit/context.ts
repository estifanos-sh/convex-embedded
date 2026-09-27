import type { GenericDataModel, GenericQueryCtx, SystemDataModel } from "convex/server";

import type { Reader } from "../../src/runtime/database";
import type { FileActions } from "../../src/runtime/file";
import type { Scheduler } from "../../src/runtime/scheduler";

/**
 * Hosted function contexts a test hands to server code that reads only the members it fakes; the
 * one cast per builder is the boundary between the partial fake and Convex's full context type.
 */
export const queryCtx = (
  partial: Partial<GenericQueryCtx<GenericDataModel>> & Record<string, unknown>,
): GenericQueryCtx<GenericDataModel> => partial as unknown as GenericQueryCtx<GenericDataModel>;

/** A query context whose fake `runQuery` routes every reference, the app query's included, by its path. */
export const routedQueryCtx = (
  partial: Record<string, unknown>,
): GenericQueryCtx<GenericDataModel> => partial as unknown as GenericQueryCtx<GenericDataModel>;

/**
 * The services the embedded contexts declare only as `Record<string, unknown>` and the system
 * reader they type over the application's tables. Tests reach the real types here until the
 * context types name them.
 */
export const scheduler = (ctx: { scheduler: unknown }): Scheduler => ctx.scheduler as Scheduler;

export const files = (ctx: { storage: unknown }): FileActions => ctx.storage as FileActions;

export const system = (db: { system: unknown }): Reader<SystemDataModel> =>
  db.system as Reader<SystemDataModel>;
