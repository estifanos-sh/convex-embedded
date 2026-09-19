import { errorMessage } from "../lib/error";
import { validateStorageArtifact, type StorageArtifactModule } from "../storage/artifact";

const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);

export function loadBunNativeModule(): StorageArtifactModule {
  const explicit = process.env.CONVEX_EMBEDDED_NATIVE;
  if (explicit !== undefined) {
    const artifact = absoluteArtifactPath(explicit);
    if (artifact === undefined) {
      throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
    }
    return validateStorageArtifact(require(artifact), artifact);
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

export function bunNativeTarget(platform = process.platform, arch = process.arch): string {
  if (platform === "linux") return `linux-${arch}-gnu`;
  return `${platform}-${arch}`;
}

/** The path when it names a `.node` artifact absolutely, else `undefined`. */
export function absoluteArtifactPath(path: string): string | undefined {
  return path.endsWith(".node") && (path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path))
    ? path
    : undefined;
}

function bunNativeArtifactError(target: string, failures: string[]): string {
  return [
    "ConvexEmbeddedClient could not load the native storage artifact.",
    `Reinstall so the optional dependency ${platformPackagePrefix}${target} is present, set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`vp run @estifanos-sh/convex-embedded#native\` to build one.`,
    "Checked:",
    ...failures,
  ].join("\n");
}
