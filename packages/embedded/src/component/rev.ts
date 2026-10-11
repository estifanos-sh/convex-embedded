import { at, revisionFunctions as functions } from "./definitions";
import { mutation, query } from "./server";

export { at };

export const create = mutation(functions.create);
export const retain = mutation(functions.retain);
export const get = query(functions.get);
export const list = query(functions.list);
export const restore = mutation(functions.restore);
export const remove = mutation(functions.remove);

// Convex keeps this module's evaluated context for the next call it serves (convex-backend
// `AnalyzedModule::reuse_context`), so a call evaluates no module; the component keeps no module
// state, so nothing leaks between calls.
export const experimental_reuseContext = true;
