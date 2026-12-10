import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./mount";
import { Calls } from "./calls";
import { embeddedManifest } from "./_embedded/contract";
import schema from "./schema";

export const experimental_reuseContext = true;

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});
export const { push } = embedded;
export const pull = Calls.pull(embedded.pull);
