import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath, URL } from "node:url";
import { parseEnv } from "node:util";

type Environment = Readonly<Record<string, string | undefined>>;

export const workspaceRoot = fileURLToPath(new URL("../", import.meta.url));
export const workspaceEnvFile = new URL("../.env.local", import.meta.url);

export function environmentValue(
  name: string,
  file: string | URL = workspaceEnvFile,
  overrides: Environment = process.env,
): string | undefined {
  const override = overrides[name]?.trim();
  if (override) return override;
  if (!existsSync(file)) return undefined;
  return parseEnv(readFileSync(file, "utf8"))[name]?.trim() || undefined;
}

export function workspaceVp(): string {
  return environmentValue("CONVEX_EMBEDDED_VP") ?? resolve(workspaceRoot, "node_modules/.bin/vp");
}
