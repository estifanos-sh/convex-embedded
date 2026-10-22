/**
 * The Bun worker loads its addon through this module: the one `CONVEX_EMBEDDED_NATIVE` names, or
 * the packaged one for this platform. Every packaged branch below names its addon with a literal
 * `require` specifier: `bun build --compile` can only embed a file it resolves statically, and
 * `vp pack` transpiles this module rather than bundling it because every bundler in the chain
 * rewrites a bare `require` into a `createRequire` call that resolves at runtime. The literal `require` calls must survive to the published file,
 * `dist/bun/native.mjs`, whose `../native/<target>` is the package's own `dist/native/<target>`.
 *
 * Transpiled alone, this module reaches the typed error through the package's own `bun` entry, so a
 * caller's `instanceof EmbeddedError` holds for the class every other failure throws.
 */
import { EmbeddedError } from "@estifanos-sh/convex-embedded/bun";

/** The loaded Bun addon, an opaque module the Bun worker hands to the store binding. */
export const native: unknown = requirePlatformAddon();

function requirePlatformAddon(): unknown {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  if (explicit !== undefined) return require(explicit);
  if (process.platform === "darwin" && process.arch === "arm64") {
    return require("../native/darwin-arm64/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "x64") {
    return require("../native/win32-x64/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "arm64") {
    return require("../native/linux-arm64-gnu/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "x64") {
    return require("../native/linux-x64-gnu/convex-embedded.node");
  }
  throw new EmbeddedError(
    "EMBEDDED_DEFINITION",
    `@estifanos-sh/convex-embedded carries no Bun addon for ${process.platform}-${process.arch}.`,
  );
}
