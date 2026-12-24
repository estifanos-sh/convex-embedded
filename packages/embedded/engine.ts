import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const MODULE = fileURLToPath(new URL("./dist/wasm/sequence.js", import.meta.url));
const BUILD = fileURLToPath(new URL("../../tools/build.ts", import.meta.url));

/**
 * The engine module, built as a build first imports it. The build writes it as JavaScript holding
 * the Wasm in base64, so a bundler without this plugin, Convex's over an app's source among them,
 * loads it as any module.
 */
export const engine = {
  name: "engine",
  enforce: "pre" as const,
  resolveId: (source: string): string | undefined =>
    source.endsWith("/dist/wasm/sequence.js") ? MODULE : undefined,
  load: (id: string): { code: string; moduleType: "js" } | undefined => {
    if (id !== MODULE) return undefined;
    execFileSync(process.execPath, [BUILD, "sequence"], { stdio: "inherit" });
    return { code: readFileSync(MODULE, "utf8"), moduleType: "js" };
  },
};
