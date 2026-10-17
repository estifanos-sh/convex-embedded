import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { BundleIdentity } from "../worker/identity";
import { EmbeddedDefinitionError } from "../lib/error";
import { Coordinator } from "./coordinator/runtime";

const bundle = BundleIdentity.decode(embeddedIdentity);
if (bundle === undefined) {
  throw new EmbeddedDefinitionError("ConvexEmbeddedClient received a malformed bundle identity.");
}
Coordinator.open(bundle);
