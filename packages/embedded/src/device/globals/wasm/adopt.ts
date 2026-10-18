/**
 * The first argument with which the shim makes a JS API object of an entity the engine already
 * holds (an instance's export, a compiled module) rather than a new one; no application reaches
 * it, so no application adopts a handle.
 */
export const ADOPT = Symbol("adopt");
