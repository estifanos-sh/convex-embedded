import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "../../../../../demos/notes/convex/_generated/api";
import { Calls } from "./calls";
import { embeddedManifest } from "./embedded.generated";
import schema from "./schema";

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});
export const { push } = embedded;
export const pull = Calls.pull(embedded.pull);

// Convex keeps this module's evaluated context for the next call it serves, so a warm call
// evaluates no module (the embedded server and its engine); the module keeps no state.
export const experimental_reuseContext = true;
