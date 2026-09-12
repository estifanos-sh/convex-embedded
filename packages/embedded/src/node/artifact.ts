import { existsSync } from "node:fs";
import { dirname, extname, isAbsolute, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { errorMessage } from "../lib/error";
import { validateStorageArtifact, type StorageArtifactModule } from "../storage/artifact";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));

const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

export function loadNativeModule(): StorageArtifactModule {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  const unsupported = nativePlatformUnsupported();
  if (!explicit && unsupported) throw new Error(unsupported);
  const candidates = nativeArtifactCandidates();
  const failures: string[] = [];

  if (explicit) {
    if (!existsSync(explicit)) {
      throw new Error(`CONVEX_EMBEDDED_NATIVE names no artifact at ${explicit}`);
    }
    const loaded = validateStorageArtifact(require(explicit), explicit);
    if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1") {
      console.error(`Loaded native artifact: ${explicit}`);
    }
    return loaded;
  }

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
 * `require` loads the addon in place: the file macOS holds a code-signature validation for is the
 * file every later process opens, so a loader that copies, renames, or otherwise moves the addon
 * per open forfeits that and pays a near-second revalidation on a 21 MB artifact.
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
