import { createRequire } from "node:module";

import { errorMessage } from "../lib/error";
import { validateStorageArtifact, type StorageArtifactModule } from "../storage/artifact";

/**
 * Prebuilt addons ship as one optional dependency per target rather than inside this package, so an
 * install downloads a single addon instead of every supported platform's.
 */
const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

const require = createRequire(import.meta.url);

/**
 * Loads the platform native storage artifact.
 *
 * @remarks
 * An addon is loaded from wherever it is installed, with no copy. This resolver therefore has only
 * three places to look, and none of them is a guess about the repository layout.
 *
 * The specifiers are assembled at runtime and so are deliberately *not* statically analyzable: this
 * path never constrains `bun build`, and a single-file binary names its addon directly instead —
 * see `@estifanos-sh/convex-embedded/bun/native`, or {@link ConvexEmbeddedClientOptions.native}.
 * `createRequire` is named explicitly for the same reason `src/node/artifact.ts` names it: a bare
 * `require` makes the bundler hoist a `node:module` shim into the build's shared runtime chunk,
 * which every browser bundle sharing that chunk then imports.
 *
 * @internal
 */
export function loadBunNativeModule(): StorageArtifactModule {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  if (explicit !== undefined) {
    if (!isAbsoluteArtifactPath(explicit)) {
      throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
    }
    return validateStorageArtifact(require(explicit), explicit);
  }

  const target = bunNativeTarget();
  const candidates = [
    `${platformPackagePrefix}${target}/convex-embedded.node`,
    new URL(`./native/${target}/convex-embedded.node`, import.meta.url).pathname,
    new URL(`../../dist/native/${target}/convex-embedded.node`, import.meta.url).pathname,
  ];
  const failures: string[] = [];
  for (const candidate of candidates) {
    try {
      return validateStorageArtifact(require(candidate), candidate);
    } catch (error) {
      failures.push(`  - ${candidate}: ${errorMessage(error)}`);
    }
  }
  throw new Error(bunNativeArtifactError(target, failures));
}

/** The published addon package suffix for a Bun target. @internal */
export function bunNativeTarget(platform = process.platform, arch = process.arch): string {
  if (platform === "linux") return `linux-${arch}-gnu`;
  return `${platform}-${arch}`;
}

/** @internal */
export function isAbsoluteArtifactPath(path: string): boolean {
  if (!path.endsWith(".node")) return false;
  return path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path);
}

function bunNativeArtifactError(target: string, failures: string[]): string {
  return [
    "ConvexEmbeddedClient could not load the native storage artifact.",
    `Reinstall so the optional dependency ${platformPackagePrefix}${target} is present, set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`vp run @estifanos-sh/convex-embedded#native\` to build one.`,
    "Checked:",
    ...failures,
  ].join("\n");
}
