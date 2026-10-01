import { at, revisionFunctions as functions } from "./definitions";
import { internalMutation, mutation, query } from "./server";

export { at };

export const create = mutation(functions.create);
export const retain = mutation(functions.retain);
export const restoreRead = query(functions.restoreRead);
export const get = query(functions.get);
export const list = query(functions.list);
export const restore = mutation(functions.restore);
export const remove = mutation(functions.remove);
export const removePass = internalMutation(functions.removePass);
