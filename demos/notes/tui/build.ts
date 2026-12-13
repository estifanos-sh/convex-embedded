// The notes app's device pack, written beside its generated contract as the web demo's build
// writes it (`convex/_embedded/contract.ts` and `contract.pack/`), then, with `--compile`, the
// terminal client as one binary that carries the worker, the addon, the pack and the ICU data
// (docs/content/platform/node.md, A single executable). The pack is signed with the key the root
// `.env.local`'s `CONVEX_EMBEDDED_SIGNING_KEY_FILE` names, the web demo's, so the deployment
// admits it.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { convexEmbeddedUnplugin } from "@estifanos-sh/convex-embedded/unplugin";

const notes = fileURLToPath(new URL("..", import.meta.url));
const signing = process.env.CONVEX_EMBEDDED_SIGNING_KEY_FILE;
// The plugin resolves its layout from the working directory, as every adapter does.
process.chdir(notes);
const plugin = convexEmbeddedUnplugin.bun({
  convexDir: `${notes}convex`,
  local: `${notes}local`,
  ...(signing === undefined ? {} : { pack: { signingKey: readFileSync(signing, "utf8") } }),
});
const compile = process.argv.includes("--compile");
const built = await Bun.build({
  entrypoints: [fileURLToPath(new URL("src/main.tsx", import.meta.url))],
  target: "bun",
  plugins: [plugin],
  // OpenTUI loads the native library of the host it runs on; the others are never reached.
  external: ["@opentui/core-*"],
  ...(compile
    ? { compile: { outfile: fileURLToPath(new URL("dist/notes", import.meta.url)) } }
    : { outdir: fileURLToPath(new URL("dist", import.meta.url)) }),
});
for (const log of built.logs) console.error(log);
process.exit(built.success ? 0 : 1);
