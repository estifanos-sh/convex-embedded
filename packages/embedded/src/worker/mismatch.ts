import { EmbeddedError } from "../lib/error";
import type { RuntimeIdentity } from "./protocol";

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
