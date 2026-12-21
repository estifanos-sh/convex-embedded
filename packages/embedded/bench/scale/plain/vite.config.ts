// The plain control page (`main.ts`), with React from the web demo's own install.
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite-plus";

const web = (name: string): string =>
  fileURLToPath(new URL(`../../../../../demos/notes/web/node_modules/${name}`, import.meta.url));

export default defineConfig({
  resolve: {
    alias: { react: web("react"), "react-dom": web("react-dom"), convex: web("convex") },
    dedupe: ["react", "react-dom"],
  },
});
