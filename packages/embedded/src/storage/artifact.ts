import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedError, errorMessage } from "../lib/error";
import { record } from "../lib/record";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";
import type { NativeArtifactStore } from "./native";
import type { NativeEndpoints } from "./peer";
import type { Early } from "../../../../docs/spec/sync/driver.yaml";

const PACKAGE = "@estifanos-sh/convex-embedded";

export interface ArtifactModule {
  bindingContractId(): string;
  contractId(): string;
  dial(deployment: string, header?: string): readonly string[] | null;
  Store: NativeArtifactStore;
  /** What opens an endpoint over one of the artifact's stores: the addon's, or the browser module's, relayed only. */
  Endpoint?: NativeEndpoints;
}

/** Where the core's replication client dials its deployment, and with which `Convex-Client` header. */
export interface Dialed {
  readonly url: string;
  readonly header: string;
}

/** The process loading a packaged addon: what names its target and how it requires a module. */
export interface ArtifactHost {
  platform: NodeJS.Platform;
  arch: NodeJS.Architecture;
  /** An artifact the operator named, `CONVEX_EMBEDDED_NATIVE` by default. */
  explicit: string | undefined;
  /** Created at the platform entry, so the platform package resolves from this package's installation. */
  require: NodeJS.Require;
  trace(line: string): void;
}

/** A loaded native or WASM artifact: the module both compiled-in contracts vouch for. */
export class Artifact {
  constructor(readonly module: ArtifactModule) {}

  /** Where the core dials `deployment` under `header` ({@link Early}), or none for one it refuses. */
  dial(deployment: string, header?: string): Dialed | undefined {
    const [url, named] = this.module.dial(deployment, header) ?? [];
    return url === undefined || named === undefined ? undefined : { url, header: named };
  }

  /** The artifact `value` loaded from `source`, or the first contract it fails to speak. */
  static decode(value: unknown, source: string): Artifact {
    const module = record(value);
    if (module === undefined)
      throw new EmbeddedError("EMBEDDED_RUNTIME", `storage artifact is not a module: ${source}`);
    const bindingContractId = module.bindingContractId;
    if (typeof bindingContractId !== "function") {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `storage artifact did not export bindingContractId: ${source}`,
      );
    }
    const foundBinding: unknown = bindingContractId();
    if (foundBinding !== CURRENT_STORAGE_BINDING_CONTRACT_ID) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `storage artifact binding contract mismatch at ${source}: expected ${CURRENT_STORAGE_BINDING_CONTRACT_ID}, got ${String(foundBinding)}`,
      );
    }
    const contractId = module.contractId;
    if (typeof contractId !== "function") {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `storage artifact did not export contractId: ${source}`,
      );
    }
    const foundWire: unknown = contractId();
    if (foundWire !== CURRENT_WIRE_CONTRACT_ID) {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `storage artifact wire contract mismatch at ${source}: expected ${CURRENT_WIRE_CONTRACT_ID}, got ${String(foundWire)}`,
      );
    }
    const Store = module.Store;
    const open = typeof Store === "function" ? Reflect.get(Store, "open") : record(Store)?.open;
    if (typeof open !== "function") {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `storage artifact did not export Store.open: ${source}`,
      );
    }
    // Both contract ids matched above, so `Store` is the binding those contracts describe.
    return new Artifact(value as ArtifactModule);
  }

  /**
   * The addon from the first candidate that speaks this package's contracts; an artifact the
   * operator named is the only candidate.
   *
   * `require` loads the addon in place: the file macOS holds a code-signature validation for is
   * the file every later process opens, so a loader that copies, renames, or otherwise moves the
   * addon per open forfeits that and pays a near-second revalidation on a 21 MB artifact.
   */
  static open(host: ArtifactHost): Artifact {
    const { explicit } = host;
    if (explicit !== undefined) {
      if (!/^(\/|[A-Za-z]:[\\/])/.test(explicit) || !explicit.endsWith(".node")) {
        throw new EmbeddedError(
          "EMBEDDED_RUNTIME",
          "CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact",
        );
      }
      const loaded = Artifact.decode(host.require(explicit), explicit);
      host.trace(`Loaded native artifact: ${explicit}`);
      return loaded;
    }
    const { platform, arch } = host;
    // glibc and musl share a platform and arch pair; the addon linked against the other libc
    // fails to load, so a Linux host tries the gnu addon's package and then the musl one's.
    const packages = (
      platform === "linux" ? [`linux-${arch}-gnu`, `linux-${arch}-musl`] : [`${platform}-${arch}`]
    ).map((target) => `${PACKAGE}-${target}`);
    const failures: string[] = [];
    for (const name of packages) {
      const candidate = `${name}/convex-embedded.node`;
      try {
        const path = host.require.resolve(candidate);
        const loaded = Artifact.decode(host.require(path), path);
        host.trace(`Loaded native artifact: ${path}`);
        return loaded;
      } catch (error) {
        failures.push(`  - ${candidate}: ${errorMessage(error)}`);
        host.trace(`Failed native artifact: ${candidate}: ${errorMessage(error)}`);
      }
    }
    throw new EmbeddedError(
      "EMBEDDED_RUNTIME",
      [
        "ConvexEmbeddedClient could not load the native storage artifact.",
        `${PACKAGE} carries its addon for ${platform}-${arch} in ${packages[0]}, an optional dependency installed at the same version: install it (an install that omits optional dependencies skips it), set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`node tools/build.ts native\` in a checkout to build one.`,
        "Checked:",
        ...failures,
      ].join("\n"),
    );
  }
}
