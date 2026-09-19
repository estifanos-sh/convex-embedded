import type { GenericDataModel, GenericMutationCtx, GenericQueryCtx } from "convex/server";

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
