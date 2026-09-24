import { embeddedIdentity } from "virtual:convex-embedded/identity";
import { BundleIdentity } from "./identity";
import { Coordinator } from "./coordinator/runtime";

const bundle = BundleIdentity.decode(embeddedIdentity);
if (bundle === undefined) {
  throw new Error("ConvexEmbeddedClient received a malformed bundle identity.");
}
Coordinator.open(bundle);
