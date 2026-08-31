import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, extname, isAbsolute, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { errorMessage } from "../lib/error";
import { validateStorageArtifact, type StorageArtifactModule } from "../storage/artifact";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));

/**
 * Prebuilt addons ship as one optional dependency per Node target rather than inside this package,
 * so an install downloads a single addon instead of every supported platform's.
 */
const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

/**
 * Loads and validates the platform native storage artifact.
 *
 * @internal
 */
export function loadNativeModule(): StorageArtifactModule {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  const unsupported = nativePlatformUnsupported();
  if (!explicit && unsupported) throw new Error(unsupported);
  const candidates = nativeArtifactCandidates();
  const failures: string[] = [];

  for (const candidate of candidates) {
    if (!existsSync(candidate)) continue;
    try {
      const loaded = validateStorageArtifact(require(candidate), candidate);
      if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1") {
        console.error(`Loaded native artifact: ${candidate}`);
      }
      return loaded;
    } catch (error) {
      failures.push(`${candidate}: ${errorMessage(error)}`);
      if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1") {
        console.error(`Failed native artifact: ${candidate}: ${errorMessage(error)}`);
      }
    }
  }

  throw new Error(nativeArtifactError(candidates, failures));
}

/**
 * Every path a load may hand to `require`, in order.
 *
 * @remarks
 * Each entry is a place a build actually writes the addon to: this platform's optional dependency,
 * `dist/native/<target>` beside the published entrypoint, and the same directory reached from the
 * source tree. `require` loads the addon in place — the file macOS holds a code-signature
 * validation for is the file every later process opens, so the second open of a 21 MB addon costs
 * milliseconds instead of the near-second a path it has never seen costs. A loader that copies,
 * renames, or otherwise moves the addon per open forfeits that.
 *
 * @internal
 */
export function nativeArtifactCandidates(): string[] {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  if (explicit && (!isAbsolute(explicit) || extname(explicit) !== ".node")) {
    throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
  }
  const target = nativeTarget();
  const platform = platformPackageArtifact(target);
  return unique([
    ...(explicit ? [explicit] : []),
    ...(platform ? [platform] : []),
    resolve(here, "native", target, "convex-embedded.node"),
    resolve(here, "../../dist/native", target, "convex-embedded.node"),
  ]);
}

/**
 * Locate the addon installed by this platform's optional dependency.
 *
 * A miss is ordinary: package managers skip optional dependencies whose `os`, `cpu`, or `libc`
 * do not match, and a workspace checkout has none of them installed at all.
 */
function platformPackageArtifact(target: string): string | undefined {
  const name = `${platformPackagePrefix}${target}`;
  for (const specifier of [`${name}/convex-embedded.node`, name]) {
    try {
      return require.resolve(specifier);
    } catch {
      continue;
    }
  }
  return undefined;
}

/** Return the actionable reason a Node target lacks a package-owned native artifact. @internal */
export function nativePlatformUnsupported(
  platform = process.platform,
  arch = process.arch,
): string | undefined {
  if (platform === "darwin" && arch === "x64") {
    return [
      "Convex Embedded does not ship a prebuilt Node artifact for Intel macOS (darwin-x64).",
      "Use an Apple Silicon Mac, or build a compatible .node artifact from source and set CONVEX_EMBEDDED_NATIVE to its absolute path.",
    ].join(" ");
  }
  return undefined;
}

function nativeTarget(platform = process.platform, arch = process.arch): string {
  if (platform === "darwin") return `darwin-${arch}`;
  if (platform === "win32") return `win32-${arch}`;
  if (platform === "linux") {
    return `linux-${arch}-${hasGlibc() ? "gnu" : "musl"}`;
  }
  return `${platform}-${arch}`;
}

function hasGlibc(): boolean {
  const report = process.report?.getReport() as
    | { header?: { glibcVersionRuntime?: string } }
    | undefined;
  return Boolean(report?.header?.glibcVersionRuntime);
}

function nativeArtifactError(candidates: string[], failures: string[]): string {
  const lines = [
    "ConvexEmbeddedClient could not load the native storage artifact.",
    `Reinstall so the optional dependency ${platformPackagePrefix}${nativeTarget()} is present, set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`vp run @estifanos-sh/convex-embedded#build\` to package the Node artifact.`,
    "Checked:",
    ...candidates.map((candidate) => `  - ${candidate}`),
  ];
  if (failures.length) {
    lines.push("Load failures:", ...failures.map((failure) => `  - ${failure}`));
  }
  return lines.join("\n");
}

function unique(values: string[]): string[] {
  return [...new Set(values)];
}
