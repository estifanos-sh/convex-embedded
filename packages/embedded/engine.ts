import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const MODULE = fileURLToPath(new URL("./dist/wasm/sequence.wasm", import.meta.url));
const BUILD = fileURLToPath(new URL("../../tools/build.ts", import.meta.url));

/**
 * The component's engine module, built as a build first imports it and inlined as base64, so the
 * component's bundle is plain JavaScript to Convex's bundler, Node and a test runner alike.
 */
export const engine = {
  name: "engine",
  enforce: "pre" as const,
  resolveId: (source: string): string | undefined =>
    source.endsWith("/dist/wasm/sequence.wasm") ? MODULE : undefined,
  load: (id: string): { code: string; moduleType: "js" } | undefined => {
    if (id !== MODULE) return undefined;
    execFileSync(process.execPath, [BUILD, "sequence"], { stdio: "inherit" });
    return {
      code: `export default "${readFileSync(MODULE).toString("base64")}";`,
      moduleType: "js",
    };
  },
};
