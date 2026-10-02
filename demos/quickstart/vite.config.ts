import { convexEmbedded } from "@estifanos-sh/convex-embedded/vite";
import { defineConfig } from "vite";

import schema from "./convex/schema.ts";

export default defineConfig({
  plugins: [convexEmbedded({ schema, local: "local" })],
  server: {
    headers: {
      "Cross-Origin-Opener-Policy": "same-origin",
      "Cross-Origin-Embedder-Policy": "require-corp",
    },
  },
});
