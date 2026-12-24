import { at, revisionFunctions as functions } from "./definitions";
import { mutation, query } from "./server";

export const experimental_reuseContext = true;

export { at };

export const create = mutation(functions.create);
export const retain = mutation(functions.retain);
export const get = query(functions.get);
export const list = query(functions.list);
export const newest = query(functions.newest);
export const scoped = query(functions.scoped);
export const refused = query(functions.refused);
export const placed = query(functions.placed);
export const notice = query(functions.notice);
export const restore = mutation(functions.restore);
export const remove = mutation(functions.remove);
export const dismiss = mutation(functions.dismiss);
