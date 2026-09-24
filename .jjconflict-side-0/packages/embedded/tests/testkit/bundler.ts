import { at, text } from "./value";

/** What a bundler hands a hook as `this`; tests fake only the members the hook reaches. */
export interface Context {
  addWatchFile?(id: string): void;
  warn?(message: string): void;
}

/** A bundler plugin's hooks as plain calls, whichever form the framework shipped them in. */
export interface BundlerPlugin {
  load(this: Context | BundlerPlugin | void, id: string): Promise<unknown>;
  resolveId(id: string, importer?: string): Promise<unknown>;
}

/** Calls one hook of a plugin (a function, or an object hook's handler) with the plugin as `this`. */
export function call(plugin: unknown, name: string, ...args: unknown[]): unknown {
  const value = at(plugin, name);
  const handler = typeof value === "function" ? value : at(value, "handler");
  if (typeof handler !== "function") throw new Error(`plugin has no ${name} hook`);
  return Reflect.apply(handler, plugin, args);
}

export function hooks(plugin: unknown): BundlerPlugin {
  const hooked: BundlerPlugin = {
    async load(id) {
      const value = at(plugin, "load");
      const handler = typeof value === "function" ? value : at(value, "handler");
      if (typeof handler !== "function") throw new Error("plugin has no load hook");
      return await Reflect.apply(handler, this === hooked ? plugin : this, [id]);
    },
    async resolveId(id, importer) {
      return await call(plugin, "resolveId", id, importer);
    },
  };
  return hooked;
}

/** The module id a resolveId hook answered, in either of its spellings. */
export const resolved = (value: unknown): string =>
  typeof value === "string" ? value : text(at(value, "id"));
