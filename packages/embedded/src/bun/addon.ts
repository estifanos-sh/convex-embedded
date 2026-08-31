/**
 * The platform addon, named so that `bun build --compile` can embed it.
 *
 * @remarks
 * Import this module and hand the result to `ConvexEmbeddedClientOptions.native` when the app ships
 * as a single-file binary:
 *
 * ```ts
 * import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/bun";
 * import { native } from "@estifanos-sh/convex-embedded/bun/native";
 *
 * const client = new ConvexEmbeddedClient({ schema, modules, path, native });
 * ```
 *
 * Every branch below names its addon with a literal `require` specifier, because a bundler can only
 * embed a file it can read statically — the searching resolver a normal import uses is exactly what
 * defeats embedding. Bun folds away the branches whose `process.platform`/`process.arch`
 * comparisons are statically false *before* it resolves specifiers, so a compiled binary carries
 * one addon and the other targets' packages need not be installed.
 *
 * This is a separate entrypoint so that resolution is opt-in: an app that never imports it can
 * `bun build` without this platform's addon package present.
 *
 * `vp pack` emits this module by transpiling it rather than bundling it, because every bundler in
 * the chain rewrites a bare `require` into a `createRequire` call — and a `createRequire` call
 * resolves at runtime, which is precisely the property that stops Bun from embedding the addon. The
 * literal `require` calls below are load-bearing and must survive to the published file.
 *
 * @packageDocumentation
 */

/**
 * This platform's `.node` addon.
 *
 * @public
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
  throw new Error(
    `@estifanos-sh/convex-embedded does not publish a Bun addon for ${process.platform}-${process.arch}.`,
  );
}

/**
 * glibc and musl share a `process.platform`/`process.arch` pair, so no comparison Bun can fold at
 * build time tells them apart. The musl specifier is assembled at runtime and therefore stays out
 * of a compiled binary; a musl single-file build names its addon directly instead.
 */
function requireMuslAddon(target: string, gnuFailure: unknown): unknown {
  try {
    return require(`@estifanos-sh/convex-embedded-${target}/convex-embedded.node`);
  } catch {
    throw gnuFailure;
  }
}
