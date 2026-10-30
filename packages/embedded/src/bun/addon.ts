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

function traced(addon: unknown, source: string): unknown {
  if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1")
    console.error(`Loaded native artifact: ${source}`);
  return addon;
}

function requirePlatformAddon(): unknown {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  if (explicit !== undefined) {
    if (!/^(\/|[A-Za-z]:[\\/])/.test(explicit) || !explicit.endsWith(".node")) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact",
      );
    }
    return traced(require(explicit), explicit);
  }
  if (process.platform === "darwin" && process.arch === "arm64") {
    return traced(require("../native/darwin-arm64/convex-embedded.node"), "darwin-arm64");
  }
  if (process.platform === "win32" && process.arch === "x64") {
    return traced(require("../native/win32-x64/convex-embedded.node"), "win32-x64");
  }
  if (process.platform === "linux" && process.arch === "arm64") {
    return traced(require("../native/linux-arm64-gnu/convex-embedded.node"), "linux-arm64-gnu");
  }
  if (process.platform === "linux" && process.arch === "x64") {
    return traced(require("../native/linux-x64-gnu/convex-embedded.node"), "linux-x64-gnu");
  }
  throw new EmbeddedError(
    "EMBEDDED_RUNTIME",
    `@estifanos-sh/convex-embedded carries no Bun addon for ${process.platform}-${process.arch}.`,
  );
}
