import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { Served } from "../../../../docs/spec/runtime/pack/place.yaml";

const PACKAGE = "@estifanos-sh/convex-embedded";

/** {@link Served} */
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
    } catch {}
    if (path.dirname(at) === at) return undefined;
  }
}
