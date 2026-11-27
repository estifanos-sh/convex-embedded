/**
 * The Bun worker loads its addon through this module: the one `CONVEX_EMBEDDED_NATIVE` names, or
 * the packaged one for this platform. Every packaged branch below names its addon with a literal
 * `require` specifier: `bun build --compile` can only embed a file it resolves statically, and
 * `vp pack` transpiles this module rather than bundling it because every bundler in the chain
 * rewrites a bare `require` into a `createRequire` call that resolves at runtime. The literal `require` calls must survive to the published file,
 * `dist/bun/native.mjs`, each naming the addon in its platform package
 * (`@estifanos-sh/convex-embedded-<target>`), an optional dependency installed at this package's version.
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
  const target =
    process.platform === "linux"
      ? `linux-${process.arch}-gnu`
      : `${process.platform}-${process.arch}`;
  try {
    if (target === "darwin-arm64")
      return traced(
        require("@estifanos-sh/convex-embedded-darwin-arm64/convex-embedded.node"),
        target,
      );
    if (target === "linux-x64-gnu")
      return traced(
        require("@estifanos-sh/convex-embedded-linux-x64-gnu/convex-embedded.node"),
        target,
      );
  } catch (error) {
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      `The Bun addon for ${target} ships in @estifanos-sh/convex-embedded-${target}, an optional dependency of @estifanos-sh/convex-embedded installed at the same version: install it (an install that omits optional dependencies skips it), or set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path.`,
      { cause: error },
    );
  }
  throw new EmbeddedError(
    "EMBEDDED_RUNTIME",
    `@estifanos-sh/convex-embedded publishes no Bun addon for ${target}: set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path.`,
  );
}
