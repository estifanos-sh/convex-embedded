import { existsSync } from "node:fs";
import { dirname, extname, isAbsolute, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { errorMessage } from "../lib/error";
import { record } from "../lib/record";
import { validateStorageArtifact, type StorageArtifactModule } from "../storage/artifact";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));

const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

export interface ArtifactHost {
  platform?: NodeJS.Platform;
  arch?: NodeJS.Architecture;
  /** An artifact the operator named, `CONVEX_EMBEDDED_NATIVE` by default. */
  explicit?: string;
}

/** Where this host's packaged Node addon may be, and the one it loads. */
export class NodeArtifact {
  private readonly platform: NodeJS.Platform;
  private readonly arch: NodeJS.Architecture;
  private readonly explicit: string | undefined;

  constructor(host: ArtifactHost = {}) {
    this.platform = host.platform ?? process.platform;
    this.arch = host.arch ?? process.arch;
    this.explicit = host.explicit ?? process.env.CONVEX_EMBEDDED_NATIVE;
  }

  /** Why no prebuilt addon ships for this host, when none does. */
  get unsupported(): string | undefined {
    if (this.platform === "darwin" && this.arch === "x64") {
      return [
        "Convex Embedded does not ship a prebuilt Node artifact for Intel macOS (darwin-x64).",
        "Use an Apple Silicon Mac, or build a compatible .node artifact from source and set CONVEX_EMBEDDED_NATIVE to its absolute path.",
      ].join(" ");
    }
    return undefined;
  }

  /**
   * The paths an open tries in order, the operator's explicit artifact first.
   *
   * `require` loads the addon in place: the file macOS holds a code-signature validation for is
   * the file every later process opens, so a loader that copies, renames, or otherwise moves the
   * addon per open forfeits that and pays a near-second revalidation on a 21 MB artifact.
   */
  get candidates(): string[] {
    const explicit = this.explicit;
    if (explicit && (!isAbsolute(explicit) || extname(explicit) !== ".node")) {
      throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
    }
    const target = this.target;
    const platform = platformPackageArtifact(target);
    return [
      ...new Set([
        ...(explicit ? [explicit] : []),
        ...(platform ? [platform] : []),
        resolve(here, "native", target, "convex-embedded.node"),
        resolve(here, "../../dist/native", target, "convex-embedded.node"),
      ]),
    ];
  }

  /** The addon from the first candidate that speaks this package's contracts. */
  open(): StorageArtifactModule {
    const explicit = this.explicit;
    const unsupported = this.unsupported;
    if (!explicit && unsupported) throw new Error(unsupported);
    const candidates = this.candidates;
    const failures: string[] = [];

    if (explicit) {
      if (!existsSync(explicit)) {
        throw new Error(`CONVEX_EMBEDDED_NATIVE names no artifact at ${explicit}`);
      }
      const loaded = validateStorageArtifact(require(explicit), explicit);
      trace(`Loaded native artifact: ${explicit}`);
      return loaded;
    }

    for (const candidate of candidates) {
      if (!existsSync(candidate)) continue;
      try {
        const loaded = validateStorageArtifact(require(candidate), candidate);
        trace(`Loaded native artifact: ${candidate}`);
        return loaded;
      } catch (error) {
        failures.push(`${candidate}: ${errorMessage(error)}`);
        trace(`Failed native artifact: ${candidate}: ${errorMessage(error)}`);
      }
    }

    const lines = [
      "ConvexEmbeddedClient could not load the native storage artifact.",
      `Reinstall so the optional dependency ${platformPackagePrefix}${this.target} is present, set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`vp run @estifanos-sh/convex-embedded#build\` to package the Node artifact.`,
      "Checked:",
      ...candidates.map((candidate) => `  - ${candidate}`),
    ];
    if (failures.length) {
      lines.push("Load failures:", ...failures.map((failure) => `  - ${failure}`));
    }
    throw new Error(lines.join("\n"));
  }

  private get target(): string {
    const { platform, arch } = this;
    if (platform === "darwin") return `darwin-${arch}`;
    if (platform === "win32") return `win32-${arch}`;
    if (platform === "linux") return `linux-${arch}-${glibc() ? "gnu" : "musl"}`;
    return `${platform}-${arch}`;
  }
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

function glibc(): boolean {
  const header = record(record(process.report?.getReport())?.header);
  return typeof header?.glibcVersionRuntime === "string";
}

function trace(line: string): void {
  if (process.env.CONVEX_EMBEDDED_NATIVE_TRACE === "1") console.error(line);
}
