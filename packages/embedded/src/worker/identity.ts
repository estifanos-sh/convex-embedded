import type { RuntimeIdentity } from "./protocol";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../storage/contract";
import { CURRENT_WIRE_CONTRACT_ID } from "../contract/wire";
import { EmbeddedError } from "../lib/error";
import { record, text } from "../lib/record";
import type { Identity } from "../../../../docs/spec/runtime/client.yaml";

declare const __EMBEDDED_PACKAGE_VERSION__: string | undefined;
const PACKAGE_VERSION =
  typeof __EMBEDDED_PACKAGE_VERSION__ === "string" ? __EMBEDDED_PACKAGE_VERSION__ : "0.0.0";

/** {@link Identity} */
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

  /** {@link Identity} */
  admit(identity: RuntimeIdentity): void {
    assertSameRuntimeIdentity(identity, this.runtime(identity.storageId), bundleIdentityFields);
  }

  /** {@link Identity} */
  runtime(storageId: string): RuntimeIdentity {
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

const runtimeIdentityFields = bundleIdentityFields;

const IDENTITY_FIELD_LABEL: Record<keyof RuntimeIdentity, string> = {
  moduleGraphHash: "app code",
  schemaHash: "schema",
  packageVersion: "package",
  contractId: "protocol",
  storageBindingId: "storage runtime",
  storageId: "storage",
};

export class RuntimeIdentityMismatchError extends EmbeddedError {
  constructor(readonly mismatches: Array<keyof RuntimeIdentity>) {
    const fields = mismatches.map((field) => IDENTITY_FIELD_LABEL[field]).join(", ");
    super(
      "EMBEDDED_RUNTIME",
      `Another tab is running a different version of this embedded app (${fields}). Close or reload all tabs for this site, then reopen the app.`,
    );
    this.name = "ConvexEmbeddedDeploymentMismatchError";
  }
}

export function safe(value: string): string {
  return value.replace(/[^0-9A-Z_a-z.-]/g, "_");
}
