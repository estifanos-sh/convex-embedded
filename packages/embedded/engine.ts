import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const IMPORTED = /\/dist\/wasm\/(sequence|seal)\.js$/;
const DIST = fileURLToPath(new URL("./dist/wasm/", import.meta.url));
const BUILD = fileURLToPath(new URL("../../tools/build.ts", import.meta.url));

/**
 * A module the component runs, built as a build first imports it. The build writes it as JavaScript holding
 * the Wasm in base64, so a bundler without this plugin, Convex's over an app's source among them,
 * loads it as any module.
 */
export const engine = {
  name: "engine",
  enforce: "pre" as const,
  resolveId: (source: string): string | undefined => {
    const crate = IMPORTED.exec(source)?.[1];
    return crate === undefined ? undefined : `${DIST}${crate}.js`;
  },
  load: (id: string): { code: string; moduleType: "js" } | undefined => {
    const crate = IMPORTED.exec(id)?.[1];
    if (crate === undefined || id !== `${DIST}${crate}.js`) return undefined;
    execFileSync(process.execPath, [BUILD, crate], { stdio: "inherit" });
    return { code: readFileSync(id, "utf8"), moduleType: "js" };
  },
};
