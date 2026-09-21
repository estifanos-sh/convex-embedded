import type { ModuleMap } from "../runtime/runner";

/** The component modules a replica runs in-process; the protocol stays on the deployment. */
export const embeddedComponentModules: ModuleMap = {
  merge: () => import("./merge"),
  file: () => import("./file"),
  rev: () => import("./rev"),
};
