import { errorMessage } from "../lib/error";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";

/**
 * Loaded NAPI module shape expected by the Bun adapter.
 *
 * @internal
 */
export interface BunNativeModule {
  bindingContractId(): string;
  contractId(): string;
  Store: {
    open(path: string, selectorKey?: string, defaultIdentityKey?: string): unknown;
  };
}

/**
 * Prebuilt addons ship as one optional dependency per target, so an install downloads a single
 * addon instead of every supported platform's.
 */
const platformPackagePrefix = "@estifanos-sh/convex-embedded-";

/**
 * Loads the platform native storage artifact.
 *
 * @remarks
 * Every branch below names its addon with a literal `require` specifier. Bun eliminates the
 * branches whose `process.platform`/`process.arch` comparisons are statically false *before* it
 * resolves specifiers, so `bun build --compile` embeds exactly the running target's addon and never
 * needs the other targets' packages to be installed. A resolver that searches candidate paths
 * cannot be embedded at all: the specifier is not a literal, so the bundler has nothing to copy.
 *
 * @internal
 */
export function loadBunNativeModule(): BunNativeModule {
  const explicit = Bun.env.CONVEX_EMBEDDED_NATIVE;
  if (explicit !== undefined) {
    if (!explicit.startsWith("/") && !/^[A-Za-z]:[\\/]/.test(explicit)) {
      throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
    }
    if (!explicit.endsWith(".node")) {
      throw new Error("CONVEX_EMBEDDED_NATIVE must be an absolute path to a .node artifact");
    }
    return validateBunNativeModule(require(explicit), explicit);
  }

  const target = bunNativeTarget();
  try {
    return validateBunNativeModule(requirePlatformAddon(), platformPackagePrefix + target);
  } catch (error) {
    throw new Error(bunNativeArtifactError(target, errorMessage(error)));
  }
}

function requirePlatformAddon(): unknown {
  if (process.platform === "darwin" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-darwin-arm64/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-linux-arm64-gnu/convex-embedded.node");
  }
  if (process.platform === "linux" && process.arch === "x64") {
    return require("@estifanos-sh/convex-embedded-linux-x64-gnu/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "arm64") {
    return require("@estifanos-sh/convex-embedded-win32-arm64/convex-embedded.node");
  }
  if (process.platform === "win32" && process.arch === "x64") {
    return require("@estifanos-sh/convex-embedded-win32-x64/convex-embedded.node");
  }
  throw new Error(`no prebuilt addon is published for ${bunNativeTarget()}`);
}

/**
 * Validates that a loaded module speaks both contracts this build was compiled against.
 *
 * @internal
 */
export function validateBunNativeModule(value: unknown, source: string): BunNativeModule {
  const module = value as Partial<BunNativeModule>;
  if (typeof module.bindingContractId !== "function") {
    throw new Error(`native artifact did not export bindingContractId: ${source}`);
  }
  const bindingContractId = module.bindingContractId();
  if (bindingContractId !== CURRENT_STORAGE_BINDING_CONTRACT_ID) {
    throw new Error(
      `native artifact binding contract mismatch at ${source}: expected ${CURRENT_STORAGE_BINDING_CONTRACT_ID}, got ${bindingContractId}`,
    );
  }
  if (typeof module.contractId !== "function") {
    throw new Error(`native artifact did not export contractId: ${source}`);
  }
  const contractId = module.contractId();
  if (contractId !== CURRENT_WIRE_CONTRACT_ID) {
    throw new Error(
      `native artifact wire contract mismatch at ${source}: expected ${CURRENT_WIRE_CONTRACT_ID}, got ${contractId}`,
    );
  }
  if (typeof module.Store?.open !== "function") {
    throw new Error(`native artifact did not export Store.open: ${source}`);
  }
  return module as BunNativeModule;
}

/** The published addon package suffix for a Bun target. @internal */
export function bunNativeTarget(platform = process.platform, arch = process.arch): string {
  if (platform === "linux") return `linux-${arch}-gnu`;
  return `${platform}-${arch}`;
}

function bunNativeArtifactError(target: string, reason: string): string {
  return [
    "ConvexEmbeddedClient could not load the native storage artifact.",
    `Reinstall so the optional dependency ${platformPackagePrefix}${target} is present, pass \`native\` with an addon you required yourself, or set CONVEX_EMBEDDED_NATIVE to an absolute .node artifact path.`,
    `Load failure: ${reason}`,
  ].join("\n");
}
