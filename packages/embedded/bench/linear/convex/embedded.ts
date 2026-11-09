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
