import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "../../../../../demos/app/convex/_generated/api";
import { embeddedManifest } from "./embedded.generated";
import schema from "./schema";

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});
export const { page, push, pull } = embedded;
export const { replicated, revisions } = embedded;
