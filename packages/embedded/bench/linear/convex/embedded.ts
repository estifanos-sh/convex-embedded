import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./mount";
import { Calls } from "./calls";
import { embeddedManifest } from "./_embedded/contract";
import { modules } from "./_embedded/transport/_modules";
import schema from "./schema";

export const experimental_reuseContext = true;

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  modules,
  schema,
});
export const { push } = embedded;
export const pull = Calls.pull(embedded.pull);
