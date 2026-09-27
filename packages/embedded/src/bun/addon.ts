/**
 * Every branch below names its addon with a literal `require` specifier: `bun build --compile` can
 * only embed a file it resolves statically, and `vp pack` transpiles this module rather than
 * bundling it because every bundler in the chain rewrites a bare `require` into a `createRequire`
 * call that resolves at runtime. The literal `require` calls must survive to the published file.
 */
export const native: unknown = requirePlatformAddon();

function requirePlatformAddon(): unknown {
  if (process.platform === "darwin" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-darwin-arm64/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-win32-arm64/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "x64") {
    return require("@estifanos-sh/convex-embedded-win32-x64/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "arm64") {
    try {
      return require("@estifanos-sh/convex-embedded-linux-arm64-gnu/convex-embedded.node");
    } catch (error) {
      return requireMuslAddon("linux-arm64-musl", error);
    }
  }
  if (process.platform === "linux" && process.arch === "x64") {
    try {
      return require("@estifanos-sh/convex-embedded-linux-x64-gnu/convex-embedded.node");
    } catch (error) {
      return requireMuslAddon("linux-x64-musl", error);
    }
  }
  // This file is transpiled alone and imports nothing, so it cannot reach the typed errors.
  // ast-grep-ignore: no-untyped-error
  throw new Error(
    `@estifanos-sh/convex-embedded does not publish a Bun addon for ${process.platform}-${process.arch}.`,
  );
}

/**
 * glibc and musl share a `process.platform`/`process.arch` pair, so no comparison Bun can fold at
 * build time tells them apart. This specifier is assembled at runtime and therefore stays out of a
 * compiled binary; a musl single-file build names its addon directly instead.
 */
function requireMuslAddon(target: string, gnuFailure: unknown): unknown {
  try {
    return require(`@estifanos-sh/convex-embedded-${target}/convex-embedded.node`);
  } catch {
    throw gnuFailure;
  }
}
