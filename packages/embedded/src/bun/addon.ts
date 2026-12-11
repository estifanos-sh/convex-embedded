/** {@link Loaded} {@link Literal} */
import { EmbeddedError } from "@estifanos-sh/convex-embedded/bun";
import type { Literal, Loaded, Threaded } from "../../../../docs/spec/runtime/bun.yaml";

/** {@link Threaded} */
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
    throw new EmbeddedError("EMBEDDED_RUNTIME", missing(target), { cause: error });
  }
  throw new EmbeddedError("EMBEDDED_RUNTIME", missing(target));
}

function missing(target: string): string {
  const named = "set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path";
  if (target === "darwin-arm64")
    return `The Bun addon for ${target} ships in @estifanos-sh/convex-embedded-${target}, an optional dependency of @estifanos-sh/convex-embedded installed at the same version: install it (an install that omits optional dependencies skips it), or ${named}.`;
  if (target === "linux-x64-gnu")
    return `@estifanos-sh/convex-embedded publishes no Bun addon for ${target}: its platform package carries only the pack compiler. Set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`node tools/build.ts native\` in a checkout, which places one where this loads it.`;
  return `@estifanos-sh/convex-embedded publishes no Bun addon for ${target}: ${named}.`;
}
