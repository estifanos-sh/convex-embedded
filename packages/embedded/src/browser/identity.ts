import type { RuntimeIdentity } from "./protocol";
import { browserStorageId } from "./storage";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { record, text } from "../lib/record";

declare const __EMBEDDED_PACKAGE_VERSION__: string | undefined;
const PACKAGE_VERSION =
  typeof __EMBEDDED_PACKAGE_VERSION__ === "string" ? __EMBEDDED_PACKAGE_VERSION__ : "0.0.0";

let stamped: BundleIdentity | undefined;

/**
 * What the bundler stamped into this build. The Vite or unplugin adapter hands it to the entry,
 * which stamps it before any client opens; every runtime identity this bundle presents derives
 * from it.
 */
export class BundleIdentity {
  constructor(
    readonly moduleGraphHash: string,
    readonly schemaHash: string,
  ) {}

  static decode(input: unknown): BundleIdentity | undefined {
    const fields = record(input);
    const moduleGraphHash = text(fields?.moduleGraphHash);
    const schemaHash = text(fields?.schemaHash);
    return moduleGraphHash === undefined || schemaHash === undefined
      ? undefined
      : new BundleIdentity(moduleGraphHash, schemaHash);
  }

  static stamp(input: unknown): void {
    const identity = BundleIdentity.decode(input);
    if (identity === undefined) {
      throw new Error("ConvexEmbeddedClient received a malformed bundle identity.");
    }
    stamped = identity;
  }

  static get current(): BundleIdentity {
    if (stamped === undefined) {
      throw new Error(
        "ConvexEmbeddedClient requires the @estifanos-sh/convex-embedded Vite or unplugin adapter to provide runtime identity.",
      );
    }
    return stamped;
  }

  /** Admits a runtime identity another realm presents, or refuses it by the fields that differ. */
  admit(identity: RuntimeIdentity): void {
    assertSameRuntimeIdentity(identity, this.runtime(identity.storageId), bundleIdentityFields);
  }

  /** The identity a runtime of this bundle presents for one storage id. */
  runtime(storageId = browserStorageId()): RuntimeIdentity {
    return {
      moduleGraphHash: this.moduleGraphHash,
      packageVersion: PACKAGE_VERSION,
      contractId: CURRENT_WIRE_CONTRACT_ID,
      schemaHash: this.schemaHash,
      storageId,
      storageBindingId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
    };
  }
}

export function runtimeScope(identity: RuntimeIdentity): string {
  return ["convex-embedded", "storage", safe(identity.storageId)].join(":");
}

export function assertSameRuntimeIdentity(
  actual: RuntimeIdentity,
  expected: RuntimeIdentity,
  fields: ReadonlyArray<keyof RuntimeIdentity> = runtimeIdentityFields,
): void {
  const mismatches = fields.filter((key) => actual[key] !== expected[key]);
  if (!mismatches.length) return;
  throw new RuntimeIdentityMismatchError(mismatches);
}

const bundleIdentityFields = [
  "moduleGraphHash",
  "packageVersion",
  "contractId",
  "schemaHash",
  "storageBindingId",
] as const satisfies ReadonlyArray<keyof RuntimeIdentity>;

const runtimeIdentityFields = [
  ...bundleIdentityFields,
  "setupGraphHash",
  "setupReference",
] as const satisfies ReadonlyArray<keyof RuntimeIdentity>;

const IDENTITY_FIELD_LABEL: Record<keyof RuntimeIdentity, string> = {
  moduleGraphHash: "app code",
  schemaHash: "schema",
  setupGraphHash: "setup action",
  setupReference: "setup action",
  packageVersion: "package",
  contractId: "protocol",
  storageBindingId: "storage runtime",
  storageId: "storage",
};

export class RuntimeIdentityMismatchError extends Error {
  constructor(readonly mismatches: Array<keyof RuntimeIdentity>) {
    const fields = mismatches.map((field) => IDENTITY_FIELD_LABEL[field]).join(", ");
    super(
      `Another tab is running a different version of this embedded app (${fields}). Close or reload all tabs for this site, then reopen the app.`,
    );
    this.name = "ConvexEmbeddedDeploymentMismatchError";
  }
}

function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}
