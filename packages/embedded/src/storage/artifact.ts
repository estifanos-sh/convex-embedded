import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedError, errorMessage } from "../lib/error";
import { record } from "../lib/record";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";
import type { NativeArtifactStore } from "./native";
import type { NativeEndpoints } from "./peer";
import type { NativeHosts } from "../node/core";
import type { Early } from "../../../../docs/spec/sync/driver.yaml";
import type { Linked, Loaded } from "../../../../docs/spec/runtime/port.yaml";
import type { Hosted } from "../../../../docs/spec/runtime/addon.yaml";

const PACKAGE = "@estifanos-sh/convex-embedded";

export interface ArtifactModule {
  bindingContractId(): string;
  contractId(): string;
  dial(deployment: string, header?: string): readonly string[] | null;
  Store: NativeArtifactStore;
  /** {@link Hosted} */
  Host: NativeHosts;
  /** {@link Linked} */
  Endpoint?: NativeEndpoints;
}

/** {@link Early} */
export interface Dialed {
  readonly url: string;
  readonly header: string;
}

/** {@link Loaded} */
export interface ArtifactHost {
  platform: NodeJS.Platform;
  arch: NodeJS.Architecture;
  /** {@link Loaded} */
  explicit: string | undefined;
  /** {@link Loaded} */
  require: NodeJS.Require;
  trace(line: string): void;
}

/** {@link Loaded} */
export class Artifact {
  constructor(readonly module: ArtifactModule) {}

  /** {@link Early} */
  dial(deployment: string, header?: string): Dialed | undefined {
    const [url, named] = this.module.dial(deployment, header) ?? [];
    return url === undefined || named === undefined ? undefined : { url, header: named };
  }

  /** {@link Loaded} */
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
        { data: { reason: "stale" } },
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
        { data: { reason: "stale" } },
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
    if (typeof Reflect.get(Object(module.Host), "open") !== "function") {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        `storage artifact did not export Host.open: ${source}`,
      );
    }
    // docs/spec/runtime/port.yaml, Loaded
    return new Artifact(value as ArtifactModule);
  }

  /** {@link Loaded} */
  private static missing(platform: NodeJS.Platform, arch: NodeJS.Architecture): string {
    const named = "set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path";
    if (platform === "darwin" && arch === "arm64")
      return `${PACKAGE} carries its addon for darwin-arm64 in ${PACKAGE}-darwin-arm64, an optional dependency installed at the same version: install it (an install that omits optional dependencies skips it), or ${named}.`;
    if (platform === "linux")
      return `${PACKAGE} publishes no addon for linux-${arch}: its platform package carries only the pack compiler. Set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`node tools/build.ts native\` in a checkout, which places one where this loads it.`;
    return `${PACKAGE} publishes no addon for ${platform}-${arch}: ${named}.`;
  }

  /** {@link Loaded} */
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
    // docs/spec/runtime/port.yaml, Loaded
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
        Artifact.missing(platform, arch),
        "Checked:",
        ...failures,
      ].join("\n"),
    );
  }
}
