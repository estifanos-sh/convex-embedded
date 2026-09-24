import { join } from "node:path";

import { environmentValue, workspaceRoot } from "./workspace.ts";

const deploymentNames = ["VITE_CONVEX_URL", "CONVEX_URL"] as const;
type Environment = Readonly<Record<string, string | undefined>>;

export function deploymentUrl(
  root: string = workspaceRoot,
  environment: Environment = process.env,
): string {
  const file = join(root, ".env.local");
  for (const name of deploymentNames) {
    const value = environment[name]?.trim();
    if (value) return value;
  }
  for (const name of deploymentNames) {
    const value = environmentValue(name, file, {});
    if (value) return value;
  }
  return "";
}

export function requireDeploymentUrl(
  root: string = workspaceRoot,
  environment: Environment = process.env,
): string {
  const value = deploymentUrl(root, environment);
  if (value) return value;
  throw new Error(
    `Missing Convex deployment URL. Set VITE_CONVEX_URL in ${join(
      root,
      ".env.local",
    )} or the build environment.`,
  );
}
