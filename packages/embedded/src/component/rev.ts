import { at, revisionFunctions as functions } from "./definitions";
import { internalQuery, mutation, query } from "./server";

export { at };

export const create = mutation(functions.create);
export const retain = mutation(functions.retain);
export const restoreRead = internalQuery(functions.restoreRead);
export const get = query(functions.get);
export const list = query(functions.list);
export const restore = mutation(functions.restore);
export const remove = mutation(functions.remove);
