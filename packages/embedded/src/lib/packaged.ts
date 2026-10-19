import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PACKAGE = "@estifanos-sh/convex-embedded";

/** The package's own file at `parts` under `dist`, found from the package root above this module. */
export function packaged(...parts: string[]): string | undefined {
  for (let at = path.dirname(fileURLToPath(import.meta.url)); ; at = path.dirname(at)) {
    try {
      const manifest: unknown = JSON.parse(readFileSync(path.join(at, "package.json"), "utf8"));
      if (typeof manifest === "object" && manifest !== null && "name" in manifest) {
        if (manifest.name === PACKAGE) {
          const found = path.join(at, "dist", ...parts);
          return existsSync(found) ? found : undefined;
        }
      }
    } catch {
      // no manifest in this directory
    }
    if (path.dirname(at) === at) return undefined;
  }
}
