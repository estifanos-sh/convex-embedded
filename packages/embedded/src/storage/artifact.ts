import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedError, errorMessage } from "../lib/error";
import { record } from "../lib/record";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "./contract";
import type { NativeArtifactStore } from "./native";

export interface ArtifactModule {
  bindingContractId(): string;
  contractId(): string;
  Store: NativeArtifactStore;
}

/** The process loading a packaged addon: what names its target and how it requires a module. */
export interface ArtifactHost {
  platform: NodeJS.Platform;
  arch: NodeJS.Architecture;
  /** An artifact the operator named, `CONVEX_EMBEDDED_NATIVE` by default. */
  explicit: string | undefined;
  /** Created at the platform entry, so relative candidates resolve beside the published module. */
  require: NodeJS.Require;
  trace(line: string): void;
}

const PACKAGE = "@estifanos-sh/convex-embedded-";

/** A loaded native or WASM artifact: the module both compiled-in contracts vouch for. */
export class Artifact {
  constructor(readonly module: ArtifactModule) {}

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
    if (host.platform === "darwin" && host.arch === "x64") {
      throw new EmbeddedError(
        "EMBEDDED_RUNTIME",
        "Convex Embedded does not ship a prebuilt native artifact for Intel macOS (darwin-x64). Use an Apple Silicon Mac, or build a compatible .node artifact from source and set CONVEX_EMBEDDED_NATIVE to its absolute path.",
      );
    }
    const { platform, arch } = host;
    // glibc and musl share a platform and arch pair; the addon linked against the other libc
    // fails to load, so a Linux host tries the gnu package and then the musl one.
    const targets =
      platform === "linux" ? [`linux-${arch}-gnu`, `linux-${arch}-musl`] : [`${platform}-${arch}`];
    const failures: string[] = [];
    for (const candidate of targets.flatMap((target) => [
      `${PACKAGE}${target}/convex-embedded.node`,
      `./native/${target}/convex-embedded.node`,
      `../../dist/native/${target}/convex-embedded.node`,
    ])) {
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
        `Reinstall so the optional dependency ${PACKAGE}${targets[0]} is present, set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path, or run \`uv run tool build native\` in a checkout to build one.`,
        "Checked:",
        ...failures,
      ].join("\n"),
    );
  }
}
