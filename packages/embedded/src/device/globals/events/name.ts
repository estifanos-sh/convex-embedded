/**
 * Gives `target` its source name, as Convex's bundle does with esbuild's `keepNames`: the shim's
 * bundle renames a class whose name another module also declares (`Event` to `_Event`).
 */
export const named = (target: object, name: string): void => {
  Object.defineProperty(target, "name", { value: name, configurable: true });
};
