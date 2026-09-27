import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./_generated/api";
import { embeddedManifest } from "./embedded.generated";
import schema from "./schema";

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});

export const { page, push, pull, upload } = embedded;

export const { remote, replicated, revisions } = embedded;
