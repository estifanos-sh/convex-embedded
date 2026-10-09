/**
 * Every branch below names its addon with a literal `require` specifier: `bun build --compile` can
 * only embed a file it resolves statically, and `vp pack` transpiles this module rather than
 * bundling it because every bundler in the chain rewrites a bare `require` into a `createRequire`
 * call that resolves at runtime. The literal `require` calls must survive to the published file.
 *
 * Transpiled alone, this module reaches the typed error through the package's own `bun` entry, so a
 * caller's `instanceof EmbeddedError` holds for the class every other failure throws.
 */
import { EmbeddedError } from "@estifanos-sh/convex-embedded/bun";

export const native: unknown = requirePlatformAddon();

function requirePlatformAddon(): unknown {
  if (process.platform === "darwin" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-darwin-arm64/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "x64") {
    return require("@estifanos-sh/convex-embedded-win32-x64/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-linux-arm64-gnu/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "x64") {
    return require("@estifanos-sh/convex-embedded-linux-x64-gnu/convex-embedded.node");
  }
  throw new EmbeddedError(
    "EMBEDDED_DEFINITION",
    `@estifanos-sh/convex-embedded does not publish a Bun addon for ${process.platform}-${process.arch}.`,
  );
}
