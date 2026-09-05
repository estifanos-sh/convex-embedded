import type { RuntimeIdentity } from "./protocol";
import { browserStorageId } from "./storage";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { EMBEDDED_STORE_EPOCH } from "../storage/abi";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";

declare const __EMBEDDED_PACKAGE_VERSION__: string | undefined;
const PACKAGE_VERSION =
  typeof __EMBEDDED_PACKAGE_VERSION__ === "string" ? __EMBEDDED_PACKAGE_VERSION__ : "0.0.0";
let embeddedIdentity:
  | {
      moduleGraphHash: string;
      schemaHash: string;
    }
  | undefined;

export function setEmbeddedIdentity(identity: {
  moduleGraphHash: string;
  schemaHash: string;
}): void {
  embeddedIdentity = {
    moduleGraphHash: identity.moduleGraphHash,
    schemaHash: identity.schemaHash,
  };
}

export function createRuntimeIdentity(storageId = browserStorageId()): RuntimeIdentity {
  if (!embeddedIdentity) {
    throw new Error(
      "ConvexEmbeddedClient requires the @estifanos-sh/convex-embedded Vite or unplugin adapter to provide runtime identity.",
    );
  }
  return {
    moduleGraphHash: embeddedIdentity.moduleGraphHash,
    packageVersion: PACKAGE_VERSION,
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: embeddedIdentity.schemaHash,
    storageId,
    storeFormatVersion: EMBEDDED_STORE_EPOCH,
    storageBindingId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
  };
}

export function runtimeScope(identity: RuntimeIdentity): string {
  return ["convex-embedded", "storage", safe(identity.storageId)].join(":");
}

export function assertSameRuntimeIdentity(
  actual: RuntimeIdentity,
  expected: RuntimeIdentity,
): void {
  const mismatches = runtimeIdentityFields.filter((key) => actual[key] !== expected[key]);
  if (!mismatches.length) return;
  throw new RuntimeIdentityMismatchError(mismatches);
}

export function assertSameBundleIdentity(actual: RuntimeIdentity, expected: RuntimeIdentity): void {
  const mismatches = bundleIdentityFields.filter((key) => actual[key] !== expected[key]);
  if (!mismatches.length) return;
  throw new RuntimeIdentityMismatchError(mismatches);
}

const bundleIdentityFields = [
  "moduleGraphHash",
  "packageVersion",
  "contractId",
  "schemaHash",
  "storeFormatVersion",
  "storageBindingId",
] as const satisfies ReadonlyArray<keyof RuntimeIdentity>;

const runtimeIdentityFields = [
  ...bundleIdentityFields,
  "setupGraphHash",
  "setupReference",
] as const satisfies ReadonlyArray<keyof RuntimeIdentity>;

export class RuntimeIdentityMismatchError extends Error {
  constructor(readonly mismatches: Array<keyof RuntimeIdentity>) {
    const fields = mismatches.map(identityFieldLabel).join(", ");
    super(
      `Another tab is running a different version of this embedded app (${fields}). Close or reload all tabs for this site, then reopen the app.`,
    );
    this.name = "ConvexEmbeddedDeploymentMismatchError";
  }
}

function identityFieldLabel(field: keyof RuntimeIdentity): string {
  if (field === "moduleGraphHash") return "app code";
  if (field === "schemaHash") return "schema";
  if (field === "setupGraphHash" || field === "setupReference") return "setup action";
  if (field === "packageVersion") return "package";
  if (field === "contractId") return "protocol";
  if (field === "storageBindingId") return "storage runtime";
  if (field === "storeFormatVersion") return "store format";
  return "storage";
}

function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}
