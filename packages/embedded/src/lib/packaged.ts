import { existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The package's own file at `parts` under `dist`, beside this module installed or from source. */
export function packaged(...parts: string[]): string | undefined {
  const here = path.dirname(fileURLToPath(import.meta.url));
  return [path.join(here, ...parts), path.join(here, "../../dist", ...parts)].find((candidate) =>
    existsSync(candidate),
  );
}
