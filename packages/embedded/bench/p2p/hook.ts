import { existsSync } from "node:fs";
import { registerHooks } from "node:module";
import { fileURLToPath } from "node:url";

// The notes demo's Convex sources name each other as the `.js` a TypeScript build emits; Node runs
// them as they sit, so a relative `.js` with a `.ts` beside it resolves to the `.ts`
// (docs/content/platform/node.md, "run the sources as they are laid out").
registerHooks({
  resolve(specifier, context, next) {
    if (!specifier.startsWith(".") || context.parentURL === undefined)
      return next(specifier, context);
    const source = new URL(specifier.replace(/(\.js)?$/, ".ts"), context.parentURL);
    return existsSync(fileURLToPath(source)) &&
      !existsSync(fileURLToPath(new URL(specifier, context.parentURL)))
      ? next(source.href, context)
      : next(specifier, context);
  },
});
