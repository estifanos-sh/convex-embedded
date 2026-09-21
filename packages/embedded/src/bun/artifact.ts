import { errorMessage } from "../lib/error";
import { validateStorageArtifact, type StorageArtifactModule } from "../storage/artifact";
import type { ArtifactHost } from "../node/artifact";

const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

// A static `node:module` import is hoisted into browser entry chunks when this package is packed.
const require = process.getBuiltinModule("module").createRequire(import.meta.url);

/** Where this host's packaged Bun addon may be, and the one it loads. */
export class BunArtifact {
  private readonly platform: NodeJS.Platform;
  private readonly arch: NodeJS.Architecture;
  private readonly explicit: string | undefined;

  constructor(host: ArtifactHost = {}) {
    this.platform = host.platform ?? process.platform;
    this.arch = host.arch ?? process.arch;
    this.explicit = host.explicit ?? process.env.CONVEX_EMBEDDED_NATIVE;
  }

  /** The published addon package suffix for this host. */
  get target(): string {
    if (this.platform === "linux") return `linux-${this.arch}-gnu`;
    return `${this.platform}-${this.arch}`;
  }

  /** The specifiers an open tries in order; an explicitly named artifact is the only one. */
  get candidates(): string[] {
    const explicit = this.explicit;
    if (explicit !== undefined) {
      const absolute =
        explicit.endsWith(".node") &&
        (explicit.startsWith("/") || /^[A-Za-z]:[\\/]/.test(explicit));
      if (!absolute) {
        throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
      }
      return [explicit];
    }
    const target = this.target;
    return [
      `${platformPackagePrefix}${target}/convex-embedded.node`,
      new URL(`./native/${target}/convex-embedded.node`, import.meta.url).pathname,
      new URL(`../../dist/native/${target}/convex-embedded.node`, import.meta.url).pathname,
    ];
  }

  /** The addon from the first candidate that speaks this package's contracts. */
  open(): StorageArtifactModule {
    const candidates = this.candidates;
    if (this.explicit !== undefined) {
      return validateStorageArtifact(require(this.explicit), this.explicit);
    }
    const failures: string[] = [];
    for (const candidate of candidates) {
      try {
        return validateStorageArtifact(require(candidate), candidate);
      } catch (error) {
        failures.push(`  - ${candidate}: ${errorMessage(error)}`);
      }
    }
    throw new Error(
      [
        "ConvexEmbeddedClient could not load the native storage artifact.",
        `Reinstall so the optional dependency ${platformPackagePrefix}${this.target} is present, set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`vp run @estifanos-sh/convex-embedded#native\` to build one.`,
        "Checked:",
        ...failures,
      ].join("\n"),
    );
  }
}
