import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./_generated/api";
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

export const { push, pull, admit } = embedded;
